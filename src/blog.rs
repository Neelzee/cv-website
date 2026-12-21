use crate::{
    AppState, CSP_INLINE_SCRIPTS, CSP_PREVIEW, ProjectWriter, all_images, db_err, html, non_empty,
    redirect, render_page,
    models::{
        Admin, NewTag, PostTagLink, ProjectTagLink, Tag, meta_description,
        post::{InsertPost, Langauge, NewPage, Page, Post, PostChanges, render_markdown, slugify},
        project::{InsertProject, Project, ProjectChanges},
    },
    schema::{
        admin_settings,
        admins::dsl as a_dsl,
        post_pages, post_tag_links,
        posts::{self, dsl as p_dsl},
        project_tag_links,
        projects::{self, dsl as pr_dsl},
        tags,
    },
    templates::{
        index::{About, Index},
        views::{
            AdminPostRow, AdminProjectRow, PageRow, PostFormTemplate, PostTemplate,
            PostsTemplate, ProjectFormTemplate, ProjectTemplate, ProjectsTemplate, TagCheckbox,
        },
    },
};
use actix_web::{
    Error, HttpResponse, get,
    error::{ErrorBadRequest, ErrorNotFound},
    http::{
        StatusCode,
        header::{CONTENT_SECURITY_POLICY, HeaderValue, X_FRAME_OPTIONS},
    },
    post, put,
    web::{self, Form, Json},
};
use chrono::Utc;
use diesel::{
    Connection, ExpressionMethods, OptionalExtension, PgConnection,
    QueryDsl, QueryResult, RunQueryDsl, SelectableHelper,
    dsl::{insert_into, not, now},
    result::Error as DieselError,
};
use log::{debug, info};
use serde::Deserialize;
use std::collections::HashMap;

pub const TAG_PREFIX: &str = "tag_";
const PER_PAGE: i64 = 10;

const RESERVED_SLUGS: [&str; 1] = ["new"];
const RESERVED_PAGE_SLUGS: [&str; 1] = ["edit"];

pub struct Fields(Vec<(String, String)>);

impl Fields {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn text(&self, key: &str) -> String {
        self.get(key).unwrap_or_default().to_string()
    }

    fn opt(&self, key: &str) -> Option<String> {
        non_empty(self.get(key).map(String::from))
    }

    fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn tag_ids(&self) -> Result<Vec<i32>, Error> {
        self.0
            .iter()
            .filter_map(|(k, _)| k.strip_prefix(TAG_PREFIX))
            .map(str::parse::<i32>)
            .collect::<Result<Vec<i32>, _>>()
            .map_err(|err| ErrorBadRequest(format!("Failed to parse int: {err:?}")))
    }

    fn slug(&self, title: &str) -> Result<String, Error> {
        let slug = self
            .opt("slug")
            .map(|s| slugify(&s))
            .unwrap_or_else(|| slugify(title));

        if slug.is_empty() || RESERVED_SLUGS.contains(&slug.as_str()) {
            return Err(ErrorBadRequest("Slug can't be empty or reserved"));
        }

        Ok(slug)
    }
}

struct PageInput {
    title: Option<String>,
    slug: Option<String>,
    body: String,
}

struct PostInput {
    changes: PostChanges,
    tag_ids: Vec<i32>,
    pages: Vec<PageInput>,
}

fn parse_post(f: &Fields) -> Result<PostInput, Error> {
    let title = f.text("title");
    let language = Langauge::parse(f.get("language").unwrap_or("no"))
        .ok_or_else(|| ErrorBadRequest("Unknown language"))?;
    let project_id = f
        .opt("project_id")
        .map(|id| id.parse::<i32>())
        .transpose()
        .map_err(|err| ErrorBadRequest(format!("Failed to parse int: {err:?}")))?;

    let mut pages: Vec<PageInput> = f
        .all("page_title")
        .zip(f.all("page_body"))
        .map(|(title, body)| PageInput {
            title: non_empty(Some(title.to_string())),
            slug: None,
            body: body.to_string(),
        })
        .collect();

    if pages.is_empty() {
        return Err(ErrorBadRequest("A post needs at least one page"));
    }

    if pages.len() == 1 {
        pages[0].title = None;
    } else {
        let mut seen: Vec<String> = Vec::new();
        for page in &mut pages {
            let title = page
                .title
                .as_deref()
                .ok_or_else(|| ErrorBadRequest("Every page needs a title when there are several"))?;
            let slug = slugify(title);
            if slug.is_empty() || RESERVED_PAGE_SLUGS.contains(&slug.as_str()) || seen.contains(&slug) {
                return Err(ErrorBadRequest(format!(
                    "Page title '{title}' gives an empty, reserved or duplicate slug"
                )));
            }
            seen.push(slug.clone());
            page.slug = Some(slug);
        }
    }

    Ok(PostInput {
        changes: PostChanges {
            slug: f.slug(&title)?,
            title,
            short_description: f.text("short_description"),
            language,
            published: f.has("published"),
            css: f.opt("css"),
            js: f.opt("js"),
            project_id,
        },
        tag_ids: f.tag_ids()?,
        pages,
    })
}

fn parse_project(f: &Fields) -> Result<(ProjectChanges, Vec<i32>), Error> {
    let title = f.text("title");

    Ok((
        ProjectChanges {
            slug: f.slug(&title)?,
            title,
            short_description: f.text("short_description"),
            body: f.text("body"),
            js: f.opt("js"),
            css: f.opt("css"),
            published: f.has("published"),
        },
        f.tag_ids()?,
    ))
}

fn post_by_slug(conn: &mut PgConnection, slug: &str) -> QueryResult<Post> {
    p_dsl::posts
        .filter(p_dsl::slug.eq(slug))
        .select(Post::as_select())
        .first(conn)
}

fn project_by_slug(conn: &mut PgConnection, slug: &str) -> QueryResult<Project> {
    pr_dsl::projects
        .filter(pr_dsl::slug.eq(slug))
        .select(Project::as_select())
        .first(conn)
}

fn pages_of(conn: &mut PgConnection, post_id: i32) -> QueryResult<Vec<Page>> {
    post_pages::table
        .filter(post_pages::post_id.eq(post_id))
        .order(post_pages::position)
        .select(Page::as_select())
        .load(conn)
}

fn post_tags(conn: &mut PgConnection, post_id: i32) -> QueryResult<Vec<Tag>> {
    post_tag_links::table
        .inner_join(tags::table)
        .filter(post_tag_links::post_id.eq(post_id))
        .select(Tag::as_select())
        .order(tags::tag)
        .load(conn)
}

fn project_tags(conn: &mut PgConnection, project_id: i32) -> QueryResult<Vec<Tag>> {
    project_tag_links::table
        .inner_join(tags::table)
        .filter(project_tag_links::project_id.eq(project_id))
        .select(Tag::as_select())
        .order(tags::tag)
        .load(conn)
}

pub fn all_tags(conn: &mut PgConnection) -> QueryResult<Vec<Tag>> {
    tags::table
        .select(Tag::as_select())
        .order(tags::tag)
        .load(conn)
}

fn check_tags_exist(conn: &mut PgConnection, tag_ids: &[i32]) -> Result<(), Error> {
    let tags = all_tags(conn).map_err(db_err)?;

    if let Some(tag) = tag_ids.iter().find(|id| !tags.iter().any(|t| t.id == **id)) {
        return Err(ErrorBadRequest(format!("Tag with id: {tag:?} does not exist")));
    }

    Ok(())
}

fn tag_usage(
    conn: &mut PgConnection,
    exclude_post: Option<i32>,
    exclude_project: Option<i32>,
) -> QueryResult<HashMap<i32, i64>> {
    let mut posts = post_tag_links::table
        .group_by(post_tag_links::tag_id)
        .select((post_tag_links::tag_id, diesel::dsl::count_star()))
        .into_boxed();
    if let Some(id) = exclude_post {
        posts = posts.filter(post_tag_links::post_id.ne(id));
    }

    let mut projects = project_tag_links::table
        .group_by(project_tag_links::tag_id)
        .select((project_tag_links::tag_id, diesel::dsl::count_star()))
        .into_boxed();
    if let Some(id) = exclude_project {
        projects = projects.filter(project_tag_links::project_id.ne(id));
    }

    let mut usage: HashMap<i32, i64> = HashMap::new();
    for (tag, n) in posts.load::<(i32, i64)>(conn)?.into_iter().chain(projects.load::<(i32, i64)>(conn)?) {
        *usage.entry(tag).or_default() += n;
    }
    Ok(usage)
}

fn tag_choices(
    conn: &mut PgConnection,
    checked: &[Tag],
    usage: &HashMap<i32, i64>,
) -> QueryResult<Vec<(Tag, bool, i64)>> {
    Ok(all_tags(conn)?
        .into_iter()
        .map(|tag| {
            let is_checked = checked.iter().any(|t| t.id == tag.id);
            let used = usage.get(&tag.id).copied().unwrap_or(0);
            (tag, is_checked, used)
        })
        .collect())
}

fn set_post_tags(conn: &mut PgConnection, post_id: i32, tag_ids: Vec<i32>) -> QueryResult<()> {
    diesel::delete(post_tag_links::table.filter(post_tag_links::post_id.eq(post_id))).execute(conn)?;
    if tag_ids.is_empty() {
        return Ok(());
    }
    insert_into(post_tag_links::table)
        .values(
            tag_ids
                .into_iter()
                .map(|tag_id| PostTagLink { tag_id, post_id })
                .collect::<Vec<_>>(),
        )
        .execute(conn)?;
    Ok(())
}

fn set_project_tags(conn: &mut PgConnection, project_id: i32, tag_ids: Vec<i32>) -> QueryResult<()> {
    diesel::delete(project_tag_links::table.filter(project_tag_links::project_id.eq(project_id)))
        .execute(conn)?;
    if tag_ids.is_empty() {
        return Ok(());
    }
    insert_into(project_tag_links::table)
        .values(
            tag_ids
                .into_iter()
                .map(|tag_id| ProjectTagLink { tag_id, project_id })
                .collect::<Vec<_>>(),
        )
        .execute(conn)?;
    Ok(())
}

fn save_pages(conn: &mut PgConnection, post_id: i32, pages: &[PageInput]) -> QueryResult<()> {
    let existing = pages_of(conn, post_id)?;

    diesel::update(post_pages::table.filter(post_pages::post_id.eq(post_id)))
        .set(post_pages::slug.eq(None::<String>))
        .execute(conn)?;

    for (position, page) in pages.iter().enumerate() {
        match existing.get(position) {
            Some(old) if old.title == page.title && old.body == page.body => {
                diesel::update(post_pages::table.find(old.id))
                    .set(post_pages::slug.eq(&page.slug))
                    .execute(conn)?;
            }
            Some(old) => {
                diesel::update(post_pages::table.find(old.id))
                    .set((
                        post_pages::title.eq(&page.title),
                        post_pages::slug.eq(&page.slug),
                        post_pages::body.eq(&page.body),
                        post_pages::edited.eq(now),
                    ))
                    .execute(conn)?;
            }
            None => {
                insert_into(post_pages::table)
                    .values(NewPage {
                        post_id,
                        position: position as i32,
                        title: page.title.clone(),
                        slug: page.slug.clone(),
                        body: page.body.clone(),
                    })
                    .execute(conn)?;
            }
        }
    }

    diesel::delete(
        post_pages::table
            .filter(post_pages::post_id.eq(post_id))
            .filter(post_pages::position.ge(pages.len() as i32)),
    )
    .execute(conn)?;

    Ok(())
}

pub fn about_post_id(conn: &mut PgConnection) -> QueryResult<Option<i32>> {
    Ok(admin_settings::table
        .select(admin_settings::about_post_id)
        .first::<Option<i32>>(conn)
        .optional()?
        .flatten())
}

fn admin_of(conn: &mut PgConnection, auth: Option<ProjectWriter>) -> Option<Admin> {
    auth.and_then(|ProjectWriter(claims)| {
        a_dsl::admins
            .select(Admin::as_select())
            .filter(a_dsl::username.eq(claims.sub))
            .first(conn)
            .ok()
    })
}

fn active_tags(filter: &TagFilter) -> Vec<String> {
    filter
        .tag
        .iter()
        .flat_map(|t| t.split(','))
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .collect()
}

#[get("/")]
async fn index(app: web::Data<AppState>) -> Result<Index, Error> {
    let mut conn = app.conn().await?;

    let about_id = about_post_id(&mut conn).map_err(db_err)?;

    let posts = p_dsl::posts
        .filter(p_dsl::published.eq(true))
        .order(p_dsl::created.desc())
        .select(Post::as_select())
        .load(&mut *conn)
        .map_err(db_err)?;

    let about_post = about_id.and_then(|id| posts.iter().find(|p| p.id == id));
    let about = match about_post {
        Some(post) => {
            let pages = pages_of(&mut conn, post.id).map_err(db_err)?;
            pages.first().map(|first| About {
                slug: post.slug.clone(),
                html: first.render(),
                has_more: pages.len() > 1,
            })
        }
        None => None,
    };
    let description = about_post.map(|p| meta_description(&p.short_description));

    debug!("Found {} posts", posts.len());

    Ok(Index {
        about,
        posts: posts.into_iter().filter(|p| Some(p.id) != about_id).collect(),
        site: app.site(),
        description,
    })
}

#[derive(Debug, Deserialize)]
pub struct TagFilter {
    tag: Option<String>,
    page: Option<i64>,
}

fn filtered_posts(
    admin: bool,
    tags: Vec<String>,
    about_id: Option<i32>,
) -> posts::BoxedQuery<'static, diesel::pg::Pg> {
    let mut query = p_dsl::posts.into_boxed();

    if !admin {
        query = query.filter(p_dsl::published.eq(true));
        if let Some(id) = about_id {
            query = query.filter(p_dsl::id.ne(id));
        }
    }

    for tag in tags {
        query = query.filter(
            p_dsl::id.eq_any(
                post_tag_links::table
                    .inner_join(tags::table)
                    .filter(tags::tag.eq(tag))
                    .select(post_tag_links::post_id),
            ),
        );
    }

    query
}

#[get("/posts")]
async fn posts_list(
    auth: Option<ProjectWriter>,
    app: web::Data<AppState>,
    web::Query(filter): web::Query<TagFilter>,
) -> Result<PostsTemplate, Error> {
    let mut conn = app.conn().await?;

    let admin = admin_of(&mut conn, auth);
    let active = active_tags(&filter);
    let about_id = about_post_id(&mut conn).map_err(db_err)?;

    let total = filtered_posts(admin.is_some(), active.clone(), about_id)
        .count()
        .get_result::<i64>(&mut *conn)
        .map_err(db_err)?;
    let total_pages = ((total + PER_PAGE - 1) / PER_PAGE).max(1);
    let page = filter.page.unwrap_or(1).clamp(1, total_pages);

    let posts = filtered_posts(admin.is_some(), active.clone(), about_id)
        .order(p_dsl::created.desc())
        .limit(PER_PAGE)
        .offset((page - 1) * PER_PAGE)
        .select(Post::as_select())
        .load(&mut *conn)
        .map_err(db_err)?;

    Ok(PostsTemplate {
        posts,
        admin,
        tags: all_tags(&mut conn).map_err(db_err)?,
        site: app.site(),
        active,
        page,
        total_pages,
    })
}

#[derive(Debug, Deserialize)]
pub struct NewPostQuery {
    project: Option<String>,
}

#[get("/post/new")]
async fn new_post_page(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    web::Query(query): web::Query<NewPostQuery>,
) -> Result<PostFormTemplate, Error> {
    let mut conn = app.conn().await?;

    let mut post = Post::default();
    let mut inherited = Vec::new();

    if let Some(slug) = query.project {
        let project = project_by_slug(&mut conn, &slug).map_err(db_err)?;
        inherited = project_tags(&mut conn, project.id).map_err(db_err)?;
        post.project_id = Some(project.id);
    }

    let usage = tag_usage(&mut conn, None, None).map_err(db_err)?;

    Ok(PostFormTemplate {
        tags: tag_choices(&mut conn, &inherited, &usage).map_err(db_err)?,
        language: Langauge::default(),
        pages: vec![Page::default()],
        post,
        images: all_images(&mut conn).map_err(db_err)?,
        projects: all_projects(&mut conn).map_err(db_err)?,
        action: "/post/new".to_string(),
        site: app.site(),
    })
}

fn all_projects(conn: &mut PgConnection) -> QueryResult<Vec<Project>> {
    pr_dsl::projects
        .order(pr_dsl::title)
        .select(Project::as_select())
        .load(conn)
}

#[post("/post/new")]
async fn new_post(
    auth: ProjectWriter,
    app: web::Data<AppState>,
    web::Form(form): Form<Vec<(String, String)>>,
) -> Result<HttpResponse, Error> {
    let input = parse_post(&Fields(form))?;
    let mut conn = app.conn().await?;

    check_tags_exist(&mut conn, &input.tag_ids)?;

    let admin_id = a_dsl::admins
        .filter(a_dsl::username.eq(auth.0.sub))
        .select(a_dsl::id)
        .first::<i32>(&mut *conn)
        .map_err(db_err)?;

    let c = input.changes;
    let new_post = InsertPost {
        slug: c.slug,
        title: c.title,
        short_description: c.short_description,
        language: c.language,
        published: c.published,
        css: c.css,
        js: c.js,
        admin_id,
        project_id: c.project_id,
    };

    let post = conn
        .transaction(|conn| {
            let post = insert_into(posts::table)
                .values(new_post)
                .returning(Post::as_returning())
                .get_result(conn)?;

            save_pages(conn, post.id, &input.pages)?;
            set_post_tags(conn, post.id, input.tag_ids)?;

            Ok::<_, DieselError>(post)
        })
        .map_err(db_err)?;

    info!("Created post '{}' (published: {})", post.slug, post.published);

    Ok(if post.published {
        redirect(&format!("/post/{}", post.slug))
    } else {
        redirect("/posts")
    })
}

#[get("/post/{slug}/edit")]
async fn edit_post_page(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<PostFormTemplate, Error> {
    let mut conn = app.conn().await?;

    let post = post_by_slug(&mut conn, &slug).map_err(db_err)?;
    let own = post_tags(&mut conn, post.id).map_err(db_err)?;
    let usage = tag_usage(&mut conn, Some(post.id), None).map_err(db_err)?;

    Ok(PostFormTemplate {
        tags: tag_choices(&mut conn, &own, &usage).map_err(db_err)?,
        pages: pages_of(&mut conn, post.id).map_err(db_err)?,
        action: format!("/post/{}/edit", post.slug),
        language: post.language,
        post,
        images: all_images(&mut conn).map_err(db_err)?,
        projects: all_projects(&mut conn).map_err(db_err)?,
        site: app.site(),
    })
}

#[post("/post/{slug}/edit")]
async fn edit_post(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
    web::Form(form): Form<Vec<(String, String)>>,
) -> Result<HttpResponse, Error> {
    let input = parse_post(&Fields(form))?;
    let mut conn = app.conn().await?;

    check_tags_exist(&mut conn, &input.tag_ids)?;

    let existing = post_by_slug(&mut conn, &slug).map_err(db_err)?;

    let post = conn
        .transaction(|conn| {
            let post = diesel::update(p_dsl::posts.find(existing.id))
                .set(input.changes)
                .returning(Post::as_returning())
                .get_result(conn)?;

            save_pages(conn, post.id, &input.pages)?;
            set_post_tags(conn, post.id, input.tag_ids)?;

            Ok::<_, DieselError>(post)
        })
        .map_err(db_err)?;

    info!("Edited post '{}'", post.slug);

    Ok(if post.published {
        redirect(&format!("/post/{}", post.slug))
    } else {
        redirect("/posts")
    })
}

#[post("/post/{slug}/delete")]
async fn delete_post(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<HttpResponse, Error> {
    let mut conn = app.conn().await?;

    let deleted = diesel::delete(p_dsl::posts.filter(p_dsl::slug.eq(slug.as_str())))
        .execute(&mut *conn)
        .map_err(db_err)?;

    if deleted == 0 {
        return Err(ErrorNotFound("Not found"));
    }

    info!("Deleted post '{slug}'");

    Ok(HttpResponse::Ok().finish())
}

#[post("/post/{slug}/toggle-published")]
async fn toggle_post(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<AdminPostRow, Error> {
    let mut conn = app.conn().await?;

    let post = diesel::update(p_dsl::posts.filter(p_dsl::slug.eq(slug.as_str())))
        .set(p_dsl::published.eq(not(p_dsl::published)))
        .returning(Post::as_returning())
        .get_result(&mut *conn)
        .map_err(db_err)?;

    info!("Toggled published on post '{}' (now {})", post.slug, post.published);

    Ok(AdminPostRow { post })
}

#[post("/api/page-row")]
async fn new_page_row(_auth: ProjectWriter) -> PageRow {
    PageRow { page: Page::default() }
}

fn date_line(post: &Post, page: &Page) -> String {
    match page.edited {
        Some(edited) => format!("Redigert {}", edited.format("%Y-%m-%d")),
        None => post.created.format("%Y-%m-%d").to_string(),
    }
}

async fn render_post(
    auth: Option<ProjectWriter>,
    app: web::Data<AppState>,
    slug: &str,
    page_slug: Option<&str>,
) -> Result<HttpResponse, Error> {
    let mut conn = app.conn().await?;

    let post = post_by_slug(&mut conn, slug).map_err(db_err)?;
    let is_admin = auth.is_some();

    if !post.published && !is_admin {
        return Err(ErrorNotFound("Not found"));
    }

    let pages = pages_of(&mut conn, post.id).map_err(db_err)?;
    let current = match page_slug {
        None => 0,
        Some(s) => pages
            .iter()
            .position(|p| p.slug.as_deref() == Some(s))
            .ok_or_else(|| ErrorNotFound("Not found"))?,
    };
    if pages.is_empty() {
        return Err(ErrorNotFound("Not found"));
    }

    let project = match post.project_id {
        Some(id) => pr_dsl::projects
            .find(id)
            .select(Project::as_select())
            .first(&mut *conn)
            .optional()
            .map_err(db_err)?,
        None => None,
    };

    let has_js = post.js.is_some();
    let mut res = render_page(
        StatusCode::OK,
        PostTemplate {
            description: meta_description(&post.short_description),
            language: post.language,
            date: date_line(&post, &pages[current]),
            tags: post_tags(&mut conn, post.id).map_err(db_err)?,
            post,
            pages,
            current,
            project,
            is_admin,
            site: app.site(),
        },
    )?;

    if has_js {
        res.headers_mut().insert(
            CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP_INLINE_SCRIPTS),
        );
    }

    Ok(res)
}

#[get("/post/{slug}")]
async fn get_post(
    auth: Option<ProjectWriter>,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<HttpResponse, Error> {
    render_post(auth, app, &slug, None).await
}

#[get("/post/{slug}/{page}")]
async fn get_post_page(
    auth: Option<ProjectWriter>,
    app: web::Data<AppState>,
    path: web::Path<(String, String)>,
) -> Result<HttpResponse, Error> {
    let (slug, page) = path.into_inner();
    render_post(auth, app, &slug, Some(&page)).await
}

fn filtered_projects(
    admin: bool,
    tags: Vec<String>,
) -> projects::BoxedQuery<'static, diesel::pg::Pg> {
    let mut query = pr_dsl::projects.into_boxed();

    if !admin {
        query = query.filter(pr_dsl::published.eq(true));
    }

    for tag in tags {
        query = query.filter(
            pr_dsl::id.eq_any(
                project_tag_links::table
                    .inner_join(tags::table)
                    .filter(tags::tag.eq(tag))
                    .select(project_tag_links::project_id),
            ),
        );
    }

    query
}

#[get("/projects")]
async fn projects_list(
    auth: Option<ProjectWriter>,
    app: web::Data<AppState>,
    web::Query(filter): web::Query<TagFilter>,
) -> Result<ProjectsTemplate, Error> {
    let mut conn = app.conn().await?;

    let admin = admin_of(&mut conn, auth);
    let active = active_tags(&filter);

    let projects = filtered_projects(admin.is_some(), active.clone())
        .order(pr_dsl::created.desc())
        .select(Project::as_select())
        .load(&mut *conn)
        .map_err(db_err)?;

    Ok(ProjectsTemplate {
        projects,
        admin,
        tags: all_tags(&mut conn).map_err(db_err)?,
        site: app.site(),
        active,
    })
}

#[get("/project/new")]
async fn new_project_page(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
) -> Result<ProjectFormTemplate, Error> {
    let mut conn = app.conn().await?;

    let usage = tag_usage(&mut conn, None, None).map_err(db_err)?;

    Ok(ProjectFormTemplate {
        project: Project::default(),
        tags: tag_choices(&mut conn, &[], &usage).map_err(db_err)?,
        images: all_images(&mut conn).map_err(db_err)?,
        action: "/project/new".to_string(),
        site: app.site(),
    })
}

#[post("/project/new")]
async fn new_project(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    web::Form(form): Form<Vec<(String, String)>>,
) -> Result<HttpResponse, Error> {
    let (c, tag_ids) = parse_project(&Fields(form))?;
    let mut conn = app.conn().await?;

    check_tags_exist(&mut conn, &tag_ids)?;

    let new_project = InsertProject {
        slug: c.slug,
        title: c.title,
        short_description: c.short_description,
        body: c.body,
        js: c.js,
        css: c.css,
        published: c.published,
    };

    let project = conn
        .transaction(|conn| {
            let project = insert_into(projects::table)
                .values(new_project)
                .returning(Project::as_returning())
                .get_result(conn)?;

            set_project_tags(conn, project.id, tag_ids)?;

            Ok::<_, DieselError>(project)
        })
        .map_err(db_err)?;

    info!("Created project '{}' (published: {})", project.slug, project.published);

    Ok(if project.published {
        redirect(&format!("/project/{}", project.slug))
    } else {
        redirect("/projects")
    })
}

#[get("/project/{slug}/edit")]
async fn edit_project_page(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<ProjectFormTemplate, Error> {
    let mut conn = app.conn().await?;

    let project = project_by_slug(&mut conn, &slug).map_err(db_err)?;
    let own = project_tags(&mut conn, project.id).map_err(db_err)?;
    let usage = tag_usage(&mut conn, None, Some(project.id)).map_err(db_err)?;

    Ok(ProjectFormTemplate {
        tags: tag_choices(&mut conn, &own, &usage).map_err(db_err)?,
        action: format!("/project/{}/edit", project.slug),
        project,
        images: all_images(&mut conn).map_err(db_err)?,
        site: app.site(),
    })
}

#[post("/project/{slug}/edit")]
async fn edit_project(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
    web::Form(form): Form<Vec<(String, String)>>,
) -> Result<HttpResponse, Error> {
    let (changes, tag_ids) = parse_project(&Fields(form))?;
    let mut conn = app.conn().await?;

    check_tags_exist(&mut conn, &tag_ids)?;

    let existing = project_by_slug(&mut conn, &slug).map_err(db_err)?;

    let project = conn
        .transaction(|conn| {
            let project = diesel::update(pr_dsl::projects.find(existing.id))
                .set(changes)
                .returning(Project::as_returning())
                .get_result(conn)?;

            set_project_tags(conn, project.id, tag_ids)?;

            Ok::<_, DieselError>(project)
        })
        .map_err(db_err)?;

    info!("Edited project '{}'", project.slug);

    Ok(if project.published {
        redirect(&format!("/project/{}", project.slug))
    } else {
        redirect("/projects")
    })
}

#[post("/project/{slug}/delete")]
async fn delete_project(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<HttpResponse, Error> {
    let mut conn = app.conn().await?;

    let deleted = diesel::delete(pr_dsl::projects.filter(pr_dsl::slug.eq(slug.as_str())))
        .execute(&mut *conn)
        .map_err(db_err)?;

    if deleted == 0 {
        return Err(ErrorNotFound("Not found"));
    }

    info!("Deleted project '{slug}'");

    Ok(HttpResponse::Ok().finish())
}

#[post("/project/{slug}/toggle-published")]
async fn toggle_project(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<AdminProjectRow, Error> {
    let mut conn = app.conn().await?;

    let project = diesel::update(pr_dsl::projects.filter(pr_dsl::slug.eq(slug.as_str())))
        .set(pr_dsl::published.eq(not(pr_dsl::published)))
        .returning(Project::as_returning())
        .get_result(&mut *conn)
        .map_err(db_err)?;

    info!("Toggled published on project '{}' (now {})", project.slug, project.published);

    Ok(AdminProjectRow { project })
}

#[get("/project/{slug}")]
async fn get_project(
    auth: Option<ProjectWriter>,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<HttpResponse, Error> {
    let mut conn = app.conn().await?;

    let project = project_by_slug(&mut conn, &slug).map_err(db_err)?;
    let is_admin = auth.is_some();

    if !project.published && !is_admin {
        return Err(ErrorNotFound("Not found"));
    }

    let mut posts = p_dsl::posts
        .filter(p_dsl::project_id.eq(project.id))
        .into_boxed();
    if !is_admin {
        posts = posts.filter(p_dsl::published.eq(true));
    }
    let posts = posts
        .order(p_dsl::created.desc())
        .select(Post::as_select())
        .load(&mut *conn)
        .map_err(db_err)?;

    let has_js = project.js.is_some();
    let mut res = render_page(
        StatusCode::OK,
        ProjectTemplate {
            description: meta_description(&project.short_description),
            tags: project_tags(&mut conn, project.id).map_err(db_err)?,
            project,
            posts,
            is_admin,
            site: app.site(),
        },
    )?;

    if has_js {
        res.headers_mut().insert(
            CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP_INLINE_SCRIPTS),
        );
    }

    Ok(res)
}

#[post("/preview")]
async fn preview(_auth: ProjectWriter, web::Form(form): Form<Vec<(String, String)>>) -> HttpResponse {
    html(render_markdown(Fields(form).get("preview").unwrap_or_default()))
}

#[post("/preview/full")]
async fn preview_full(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    web::Form(form): Form<Vec<(String, String)>>,
) -> Result<HttpResponse, Error> {
    let input = parse_post(&Fields(form))?;
    let c = input.changes;

    let post = Post {
        slug: c.slug,
        title: c.title,
        short_description: c.short_description,
        language: c.language,
        published: c.published,
        css: c.css,
        js: c.js,
        created: Utc::now(),
        ..Default::default()
    };
    let pages: Vec<Page> = input
        .pages
        .into_iter()
        .enumerate()
        .map(|(position, p)| Page {
            position: position as i32,
            title: p.title,
            slug: p.slug,
            body: p.body,
            ..Default::default()
        })
        .collect();

    let mut res = render_page(
        StatusCode::OK,
        PostTemplate {
            description: meta_description(&post.short_description),
            language: post.language,
            date: date_line(&post, &pages[0]),
            post,
            pages,
            current: 0,
            project: None,
            tags: Vec::new(),
            is_admin: false,
            site: app.site(),
        },
    )?;

    let headers = res.headers_mut();
    headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("SAMEORIGIN"));
    headers.insert(CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP_PREVIEW));

    Ok(res)
}

#[derive(Debug, Deserialize)]
pub struct NewTagForm {
    new_tag: String,
}

#[post("/api/tags")]
async fn new_tag(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    web::Form(form): Form<NewTagForm>,
) -> Result<TagCheckbox, Error> {
    let name = form.new_tag.trim().to_string();

    if name.is_empty() {
        return Err(ErrorBadRequest("Tag can't be empty"));
    }

    let mut conn = app.conn().await?;

    let existing = tags::table
        .filter(tags::tag.eq(&name))
        .select(Tag::as_select())
        .first(&mut *conn)
        .optional()
        .map_err(db_err)?;

    let tag = match existing {
        Some(tag) => tag,
        None => {
            let tag = insert_into(tags::table)
                .values(NewTag { tag: name })
                .returning(Tag::as_returning())
                .get_result(&mut *conn)
                .map_err(db_err)?;
            info!("Created tag '{}'", tag.tag);
            tag
        }
    };

    Ok(TagCheckbox { tag, checked: true, used_by_others: 0 })
}

#[post("/api/tags/{id}/delete")]
async fn delete_tag(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    id: web::Path<i32>,
) -> Result<HttpResponse, Error> {
    let mut conn = app.conn().await?;

    diesel::delete(tags::table.find(*id))
        .execute(&mut *conn)
        .map_err(db_err)?;

    info!("Deleted tag {}", *id);

    Ok(HttpResponse::Ok().finish())
}

#[derive(Debug, Deserialize)]
pub struct AboutForm {
    post_id: String,
}

#[post("/admin/about")]
async fn set_about(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    web::Form(form): Form<AboutForm>,
) -> Result<HttpResponse, Error> {
    let post_id = non_empty(Some(form.post_id))
        .map(|id| id.parse::<i32>())
        .transpose()
        .map_err(|err| ErrorBadRequest(format!("Failed to parse int: {err:?}")))?;

    let mut conn = app.conn().await?;

    insert_into(admin_settings::table)
        .values((admin_settings::id.eq(true), admin_settings::about_post_id.eq(post_id)))
        .on_conflict(admin_settings::id)
        .do_update()
        .set(admin_settings::about_post_id.eq(post_id))
        .execute(&mut *conn)
        .map_err(db_err)?;

    info!("About post is now {post_id:?}");

    Ok(redirect("/admin"))
}

#[derive(Deserialize)]
struct ApiPost {
    title: Option<String>,
    short_description: Option<String>,
    body: Option<String>,
    js: Option<String>,
    css: Option<String>,
    language: Option<String>,
    published: Option<bool>,
}

#[put("/api/posts/{slug}")]
async fn api_put_post(
    auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
    Json(input): Json<ApiPost>,
) -> Result<HttpResponse, Error> {
    let slug = slug.into_inner();
    if slug.is_empty() || slug != slugify(&slug) || RESERVED_SLUGS.contains(&slug.as_str()) {
        return Err(ErrorBadRequest("Slug has to be lowercase-with-dashes and not reserved"));
    }
    let language = input
        .language
        .as_deref()
        .map(|l| Langauge::parse(l).ok_or_else(|| ErrorBadRequest("Unknown language")))
        .transpose()?;

    let mut conn = app.conn().await?;
    let existing = post_by_slug(&mut conn, &slug).optional().map_err(db_err)?;

    let (post, created) = conn
        .transaction(|conn| {
            let Some(old) = existing else {
                let title = input.title.clone().ok_or(DieselError::RollbackTransaction)?;
                let admin_id = a_dsl::admins
                    .filter(a_dsl::username.eq(&auth.0.sub))
                    .select(a_dsl::id)
                    .first::<i32>(conn)?;
                let post = insert_into(posts::table)
                    .values(InsertPost {
                        slug: slug.clone(),
                        title,
                        short_description: input.short_description.clone().unwrap_or_default(),
                        language: language.unwrap_or_default(),
                        published: input.published.unwrap_or(false),
                        css: non_empty(input.css.clone()),
                        js: non_empty(input.js.clone()),
                        admin_id,
                        project_id: None,
                    })
                    .returning(Post::as_returning())
                    .get_result(conn)?;
                let body = input.body.clone().unwrap_or_default();
                save_pages(conn, post.id, &[PageInput { title: None, slug: None, body }])?;
                return Ok((post, true));
            };

            let post = diesel::update(p_dsl::posts.find(old.id))
                .set(PostChanges {
                    slug: old.slug,
                    title: input.title.clone().unwrap_or(old.title),
                    short_description: input.short_description.clone().unwrap_or(old.short_description),
                    language: language.unwrap_or(old.language),
                    published: input.published.unwrap_or(old.published),
                    css: input.css.clone().map(|c| non_empty(Some(c))).unwrap_or(old.css),
                    js: input.js.clone().map(|j| non_empty(Some(j))).unwrap_or(old.js),
                    project_id: old.project_id,
                })
                .returning(Post::as_returning())
                .get_result(conn)?;

            if let Some(body) = input.body.clone() {
                let pages = pages_of(conn, post.id)?;
                if pages.len() > 1 {
                    return Err(DieselError::RollbackTransaction);
                }
                save_pages(conn, post.id, &[PageInput { title: None, slug: None, body }])?;
            }

            Ok((post, false))
        })
        .map_err(|err| match err {
            DieselError::RollbackTransaction => ErrorBadRequest(
                "A new post needs a title, and multi-page posts can't be edited through the API",
            ),
            err => db_err(err),
        })?;

    info!("API {} post '{}'", if created { "created" } else { "updated" }, post.slug);

    Ok(if created { HttpResponse::Created() } else { HttpResponse::Ok() }
        .json(serde_json::json!({ "slug": post.slug, "published": post.published })))
}

pub fn routes(cfg: &mut web::ServiceConfig) {
    cfg.service(api_put_post)
        .service(index)
        .service(posts_list)
        .service(new_post_page)
        .service(new_post)
        .service(edit_post_page)
        .service(edit_post)
        .service(delete_post)
        .service(toggle_post)
        .service(new_page_row)
        .service(get_post)
        .service(get_post_page)
        .service(projects_list)
        .service(new_project_page)
        .service(new_project)
        .service(edit_project_page)
        .service(edit_project)
        .service(delete_project)
        .service(toggle_project)
        .service(get_project)
        .service(preview)
        .service(preview_full)
        .service(new_tag)
        .service(delete_tag)
        .service(set_about);
}
