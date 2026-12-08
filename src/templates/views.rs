use crate::models::{
    Admin, Image, Site, Tag,
    post::{Langauge, Page, Post},
    project::Project,
};
use askama::Template;
use askama_web::WebTemplate;

/// `/posts` or `/projects` with the tag filter and page number applied
fn list_url(base: &str, page: i64, active: &[String]) -> String {
    let mut url = format!("{base}?page={page}");
    if !active.is_empty() {
        url += &format!("&tag={}", urlencoding::encode(&active.join(",")));
    }
    url
}

/// Link that adds `tag` to the filter, or removes it when already selected
fn toggle_tag_url(base: &str, active: &[String], tag: &str) -> String {
    let mut next = active.to_vec();
    match next.iter().position(|t| t == tag) {
        Some(i) => {
            next.remove(i);
        }
        None => next.push(tag.to_string()),
    }
    list_url(base, 1, &next)
}

#[derive(Template, WebTemplate)]
#[template(path = "post.html")]
pub struct PostTemplate {
    pub post: Post,
    pub pages: Vec<Page>,
    pub current: usize,
    pub project: Option<Project>,
    pub language: Langauge,
    pub tags: Vec<Tag>,
    pub is_admin: bool,
    pub site: Site,
    pub description: String,
    pub date: String,
}

impl PostTemplate {
    pub fn page(&self) -> &Page {
        &self.pages[self.current]
    }

    /// The first page lives at `/post/{slug}`
    pub fn page_url(&self, page: &Page) -> String {
        match (&page.slug, page.position) {
            (Some(slug), p) if p > 0 => format!("/post/{}/{slug}", self.post.slug),
            _ => format!("/post/{}", self.post.slug),
        }
    }

    pub fn prev(&self) -> Option<&Page> {
        self.current.checked_sub(1).map(|i| &self.pages[i])
    }

    pub fn next(&self) -> Option<&Page> {
        self.pages.get(self.current + 1)
    }
}

#[derive(Template, WebTemplate)]
#[template(path = "post_form.html")]
pub struct PostFormTemplate {
    pub post: Post,
    pub pages: Vec<Page>,
    pub language: Langauge,
    pub tags: Vec<(Tag, bool, i64)>,
    pub images: Vec<Image>,
    pub projects: Vec<Project>,
    pub action: String,
    pub site: Site,
}

/// One page's inputs in the post editor, returned by "add page"
#[derive(Template, WebTemplate)]
#[template(path = "partials/page-row.html")]
pub struct PageRow {
    pub page: Page,
}

#[derive(Template, WebTemplate)]
#[template(path = "partials/tag-checkbox.html")]
pub struct TagCheckbox {
    pub tag: Tag,
    pub checked: bool,
    pub used_by_others: i64,
}

#[derive(Template, WebTemplate)]
#[template(path = "login.html")]
pub struct LoginTemplate {
    pub site: Site,
    pub error: Option<String>,
}

#[derive(Template, WebTemplate)]
#[template(path = "posts.html")]
pub struct PostsTemplate {
    pub admin: Option<Admin>,
    pub posts: Vec<Post>,
    pub tags: Vec<Tag>,
    pub site: Site,
    pub active: Vec<String>,
    pub page: i64,
    pub total_pages: i64,
}

impl PostsTemplate {
    pub fn page_url(&self, page: i64) -> String {
        list_url("/posts", page, &self.active)
    }

    pub fn is_active(&self, tag: &str) -> bool {
        self.active.iter().any(|t| t == tag)
    }

    pub fn tag_url(&self, tag: &str) -> String {
        toggle_tag_url("/posts", &self.active, tag)
    }
}

#[derive(Template, WebTemplate)]
#[template(path = "projects.html")]
pub struct ProjectsTemplate {
    pub admin: Option<Admin>,
    pub projects: Vec<Project>,
    pub tags: Vec<Tag>,
    pub site: Site,
    pub active: Vec<String>,
}

impl ProjectsTemplate {
    pub fn is_active(&self, tag: &str) -> bool {
        self.active.iter().any(|t| t == tag)
    }

    pub fn tag_url(&self, tag: &str) -> String {
        toggle_tag_url("/projects", &self.active, tag)
    }
}

#[derive(Template, WebTemplate)]
#[template(path = "project.html")]
pub struct ProjectTemplate {
    pub project: Project,
    pub posts: Vec<Post>,
    pub tags: Vec<Tag>,
    pub is_admin: bool,
    pub site: Site,
    pub description: String,
}

#[derive(Template, WebTemplate)]
#[template(path = "project_form.html")]
pub struct ProjectFormTemplate {
    pub project: Project,
    pub tags: Vec<(Tag, bool, i64)>,
    pub images: Vec<Image>,
    pub action: String,
    pub site: Site,
}

#[derive(Template, WebTemplate)]
#[template(path = "partials/admin-post.html")]
pub struct AdminPostRow {
    pub post: Post,
}

#[derive(Template, WebTemplate)]
#[template(path = "partials/admin-project.html")]
pub struct AdminProjectRow {
    pub project: Project,
}

#[derive(Template, WebTemplate)]
#[template(path = "partials/image.html")]
pub struct ImageItem {
    pub image: Image,
}

#[derive(Template, WebTemplate)]
#[template(path = "admin.html")]
pub struct AdminTemplate {
    pub site: Site,
    pub status: crate::admin::Status,
    /// `(id, title)` of every published post, for the about-post picker
    pub posts: Vec<(i32, String)>,
    /// 0 when no about post is set
    pub about_id: i32,
}

#[derive(Template, WebTemplate)]
#[template(path = "not_found.html")]
pub struct NotFoundTemplate {
    pub site: Site,
}
