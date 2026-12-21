use crate::{
    models::{Admin, COST, Image, NewImage, Site, post::slugify},
    rate_limit::{LoginLimiter, MAX_PER_IP, MAX_PER_USER},
    schema::{
        admins::{self, dsl as a_dsl},
        api_keys,
        images,
        posts::dsl as p_dsl,
        projects::dsl as pr_dsl,
    },
    templates::views::{ImageItem, LoginTemplate, NotFoundTemplate},
};
use actix_files::NamedFile;
use actix_multipart::form::{MultipartForm, tempfile::TempFile, text::Text};
use actix_web::{
    App, Error, FromRequest, HttpRequest, HttpResponse, HttpServer,
    body::MessageBody,
    cookie::{Cookie, SameSite, time},
    dev::{ServiceRequest, ServiceResponse},
    error::{
        ErrorBadRequest, ErrorConflict, ErrorInternalServerError, ErrorNotFound,
        ErrorServiceUnavailable, ErrorUnauthorized, InternalError,
    },
    get,
    http::{
        StatusCode,
        header::{
            AUTHORIZATION, CACHE_CONTROL, CONTENT_SECURITY_POLICY, ContentType, HeaderName, HeaderValue, LOCATION,
            REFERRER_POLICY, RETRY_AFTER, STRICT_TRANSPORT_SECURITY, X_CONTENT_TYPE_OPTIONS,
            X_FRAME_OPTIONS,
        },
    },
    middleware::{ErrorHandlerResponse, ErrorHandlers, Logger, Next, from_fn},
    post,
    web::{self, Form},
};
use anyhow::{Context, Result, anyhow, bail};
use askama::Template;
use diesel::{
    Connection, ExpressionMethods, OptionalExtension, PgConnection, QueryDsl, QueryResult, RunQueryDsl, SelectableHelper, dsl::insert_into, r2d2::{ConnectionManager, Pool, PooledConnection}, result::{DatabaseErrorKind, Error as DieselError},
};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};
use dotenvy::dotenv;
use futures_util::future::LocalBoxFuture;
use sha2::{Digest, Sha256};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use log::{error, info, warn};
use serde::{Deserialize, Serialize};
use std::{
    env, future::{Ready, ready}, path::PathBuf, sync::RwLock, time::{Duration, SystemTime, UNIX_EPOCH},
};

pub mod admin;
pub mod blog;
pub mod models;
pub mod rate_limit;
pub mod schema;
#[cfg(debug_assertions)]
pub mod seed;
pub mod templates;
pub mod highlight;

pub const TOKEN: &'static str = "token";

pub type DbPool = Pool<ConnectionManager<PgConnection>>;
pub type DbConn = PooledConnection<ConnectionManager<PgConnection>>;

pub struct AppState {
    pub pool: DbPool,
    pub secret: String,
    pub upload_dir: PathBuf,
    pub site_url: String,
    pub login_limiter: LoginLimiter,
    pub dummy_hash: String,
    pub started: std::time::Instant,
    site: RwLock<Site>,
}

impl AppState {
    pub async fn conn(&self) -> Result<DbConn, Error> {
        let pool = self.pool.clone();

        web::block(move || pool.get())
            .await
            .map_err(ErrorInternalServerError)?
            .map_err(|err| {
                error!("No database connection available: {err}");
                ErrorServiceUnavailable(err)
            })
    }

    pub fn cv_path(&self) -> PathBuf {
        self.upload_dir.join("cv.pdf")
    }

    pub fn files_dir(&self) -> PathBuf {
        self.upload_dir.join("files")
    }

    pub fn site(&self) -> Site {
        self.site.read().unwrap().clone()
    }

    pub fn refresh_site(&self, conn: &mut PgConnection) -> QueryResult<()> {
        let site = Site {
            links: admin::load_links(conn)?,
            has_cv: self.cv_path().exists(),
        };

        *self.site.write().unwrap() = site;

        Ok(())
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    /// Subject
    pub sub: String,
    pub exp: usize,
    pub scope: String,
}

pub const SCOPE: &'static str = "projects:write";

pub fn issue_token(secret: &str, user: &str) -> Result<String> {
    let claims = Claims {
        sub: user.to_string(),
        exp: (SystemTime::now() + Duration::from_hours(12))
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as usize,
        scope: SCOPE.to_string(),
    };
    Ok(encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )?)
}

pub fn redirect(to: &str) -> HttpResponse {
    HttpResponse::SeeOther()
        .insert_header((LOCATION, to))
        .finish()
}

fn to_login() -> Error {
    InternalError::from_response("Unauthorized", redirect("/login")).into()
}

pub fn db_err(err: DieselError) -> Error {
    match err {
        DieselError::NotFound => ErrorNotFound("Not found"),
        DieselError::DatabaseError(DatabaseErrorKind::UniqueViolation, info) => {
            ErrorConflict(info.message().to_string())
        }
        DieselError::DatabaseError(DatabaseErrorKind::ForeignKeyViolation, info) => {
            ErrorBadRequest(info.message().to_string())
        }
        err => {
            error!("Database error: {err}");
            ErrorInternalServerError(err)
        }
    }
}

pub fn html(body: String) -> HttpResponse {
    HttpResponse::Ok()
        .content_type(ContentType::html())
        .body(body)
}

pub fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.trim().is_empty())
}

pub struct ProjectWriter(pub Claims);
pub struct CookieAdmin(pub Claims);

fn cookie_claims(req: &HttpRequest) -> Option<Claims> {
    let secret = req.app_data::<web::Data<AppState>>()?.secret.as_bytes();
    let token = req.cookie(TOKEN)?;
    let data = decode::<Claims>(
        token.value(),
        &DecodingKey::from_secret(secret),
        &Validation::default(),
    )
    .ok()?;

    data.claims
        .scope
        .split(" ")
        .any(|s| s == SCOPE)
        .then_some(data.claims)
}

pub fn hash_key(key: &str) -> String {
    Sha256::digest(key.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl FromRequest for CookieAdmin {
    type Error = Error;

    type Future = Ready<std::result::Result<Self, Self::Error>>;

    fn from_request(req: &HttpRequest, _: &mut actix_web::dev::Payload) -> Self::Future {
        ready(cookie_claims(req).map(CookieAdmin).ok_or_else(to_login))
    }
}

impl FromRequest for ProjectWriter {
    type Error = Error;

    type Future = LocalBoxFuture<'static, std::result::Result<Self, Self::Error>>;

    fn from_request(req: &HttpRequest, _: &mut actix_web::dev::Payload) -> Self::Future {
        if let Some(claims) = cookie_claims(req) {
            return Box::pin(ready(Ok(ProjectWriter(claims))));
        }

        let key = req
            .headers()
            .get(AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer "))
            .map(hash_key);
        let app = req.app_data::<web::Data<AppState>>().cloned();

        Box::pin(async move {
            let (Some(hash), Some(app)) = (key, app) else {
                return Err(to_login());
            };
            let mut conn = app.conn().await?;

            let found = api_keys::table
                .filter(api_keys::hash.eq(hash))
                .select(api_keys::id)
                .first::<i32>(&mut *conn)
                .optional()
                .map_err(db_err)?;
            if found.is_none() {
                return Err(ErrorUnauthorized("Invalid API key"));
            }

            let sub = a_dsl::admins
                .order(a_dsl::id)
                .select(a_dsl::username)
                .first::<String>(&mut *conn)
                .map_err(db_err)?;

            Ok(ProjectWriter(Claims {
                sub,
                exp: 0,
                scope: SCOPE.to_string(),
            }))
        })
    }
}

pub fn all_images(conn: &mut PgConnection) -> QueryResult<Vec<Image>> {
    images::table
        .select(Image::as_select())
        .order(images::id.desc())
        .load(conn)
}

#[derive(Debug, Deserialize)]
pub struct LogInForm {
    username: String,
    password: String,
}

pub fn render_page(status: StatusCode, template: impl Template) -> Result<HttpResponse, Error> {
    let body = template.render().map_err(ErrorInternalServerError)?;

    Ok(HttpResponse::build(status)
        .content_type(ContentType::html())
        .body(body))
}

fn client_ip(req: &HttpRequest) -> String {
    req.headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .map(|ip| ip.trim().to_string())
        .filter(|ip| !ip.is_empty())
        .or_else(|| req.peer_addr().map(|addr| addr.ip().to_string()))
        .unwrap_or_else(|| "unknown".to_string())
}

#[post("/login")]
async fn login(
    req: HttpRequest,
    app: web::Data<AppState>,
    web::Form(form): Form<LogInForm>,
) -> Result<HttpResponse, Error> {
    let ip_key = format!("ip:{}", client_ip(&req));
    let user_key = format!("user:{}", form.username.trim().to_lowercase());

    let blocked = app
        .login_limiter
        .check(&ip_key, MAX_PER_IP)
        .map_err(|wait| ("IP", wait))
        .and(
            app.login_limiter
                .check(&user_key, MAX_PER_USER)
                .map_err(|wait| ("username", wait)),
        );

    if let Err((limit, wait)) = blocked {
        warn!(
            "Login blocked by {limit} rate limit for {} (user '{}'), retry in {wait:?}",
            client_ip(&req),
            form.username.trim()
        );
        let mut res = render_page(
            StatusCode::TOO_MANY_REQUESTS,
            LoginTemplate {
                site: app.site(),
                error: Some("For mange forsøk, prøv igjen seinare.".to_string()),
            },
        )?;
        res.headers_mut().insert(
            RETRY_AFTER,
            HeaderValue::from_str(&wait.as_secs().max(1).to_string())
                .map_err(ErrorInternalServerError)?,
        );
        return Ok(res);
    }

    let admin = {
        let mut conn = app.conn().await?;

        admins::table
            .select(Admin::as_select())
            .filter(a_dsl::username.eq(form.username.trim()))
            .first(&mut *conn)
            .optional()
            .map_err(db_err)?
    };

    let dummy_hash = app.dummy_hash.clone();
    let password = form.password;
    let admin = web::block(move || match admin {
        Some(admin) => admin
            .verify(password)
            .inspect_err(|err| error!("Password verification failed: {err}"))
            .unwrap_or(false)
            .then_some(admin),
        None => {
            let _ = bcrypt::verify(password, &dummy_hash);
            None
        }
    })
    .await
    .map_err(ErrorInternalServerError)?;

    let Some(admin) = admin else {
        warn!(
            "Failed login from {} for user '{}'",
            client_ip(&req),
            form.username.trim()
        );
        app.login_limiter.fail(&ip_key);
        app.login_limiter.fail(&user_key);

        return render_page(
            StatusCode::UNAUTHORIZED,
            LoginTemplate {
                site: app.site(),
                error: Some("Feil brukarnamn eller passord.".to_string()),
            },
        );
    };

    app.login_limiter.clear(&ip_key);
    app.login_limiter.clear(&user_key);

    info!("Login by '{}' from {}", admin.username, client_ip(&req));

    let token = issue_token(&app.secret, &admin.username).map_err(|err| {
        error!("Failed to issue token: {err}");
        ErrorInternalServerError(err)
    })?;

    let cookie = Cookie::build(TOKEN, token)
        .path("/")
        .http_only(true)
        .same_site(SameSite::Strict)
        .secure(!cfg!(debug_assertions))
        .max_age(time::Duration::hours(12))
        .finish();

    Ok(HttpResponse::SeeOther()
        .cookie(cookie)
        .insert_header((LOCATION, "/posts"))
        .finish())
}

#[get("/login")]
async fn login_page(app: web::Data<AppState>) -> LoginTemplate {
    LoginTemplate {
        site: app.site(),
        error: None,
    }
}

#[post("/logout")]
async fn logout() -> HttpResponse {
    let mut cookie = Cookie::build(TOKEN, "").path("/").finish();
    cookie.make_removal();

    HttpResponse::SeeOther()
        .cookie(cookie)
        .insert_header((LOCATION, "/posts"))
        .finish()
}

#[get("/robots.txt")]
async fn robots(app: web::Data<AppState>) -> HttpResponse {
    HttpResponse::Ok().content_type(ContentType::plaintext()).body(format!(
        "User-agent: *\nDisallow: /login\nDisallow: /admin\nDisallow: /preview\n\nSitemap: {}/sitemap.xml\n",
        app.site_url
    ))
}

#[get("/sitemap.xml")]
async fn sitemap(app: web::Data<AppState>) -> Result<HttpResponse, Error> {
    let (posts, projects) = {
        let mut conn = app.conn().await?;

        let posts = p_dsl::posts
            .filter(p_dsl::published.eq(true))
            .order(p_dsl::created.desc())
            .select(p_dsl::slug)
            .load::<String>(&mut *conn)
            .map_err(db_err)?;
        let projects = pr_dsl::projects
            .filter(pr_dsl::published.eq(true))
            .order(pr_dsl::created.desc())
            .select(pr_dsl::slug)
            .load::<String>(&mut *conn)
            .map_err(db_err)?;
        (posts, projects)
    };

    let urls = ["".to_string(), "/posts".to_string(), "/projects".to_string()]
        .into_iter()
        .chain(posts.into_iter().map(|slug| format!("/post/{slug}")))
        .chain(projects.into_iter().map(|slug| format!("/project/{slug}")))
        .map(|path| format!("  <url><loc>{}{path}</loc></url>\n", app.site_url))
        .collect::<String>();

    Ok(HttpResponse::Ok()
        .content_type("application/xml")
        .body(format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n{urls}</urlset>\n"
        )))
}

#[derive(MultipartForm)]
pub struct UploadForm {
    slug: Option<Text<String>>,
    alt: Text<String>,
    file: TempFile,
}

const IMAGE_EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif"];

#[post("/images")]
async fn upload_image(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    MultipartForm(form): MultipartForm<UploadForm>,
) -> Result<ImageItem, Error> {
    let file_name = form.file.file_name.clone().unwrap_or_default();
    let (stem, ext) = file_name
        .rsplit_once('.')
        .map(|(stem, ext)| (stem.to_string(), ext.to_lowercase()))
        .ok_or_else(|| ErrorBadRequest("File needs an extension"))?;

    if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(ErrorBadRequest(format!(
            "Unsupported file type, expected one of {IMAGE_EXTENSIONS:?}"
        )));
    }

    let slug = slugify(
        non_empty(form.slug.map(|s| s.0))
            .as_deref()
            .unwrap_or(&stem),
    );

    if slug.is_empty() {
        return Err(ErrorBadRequest("Slug can't be empty"));
    }

    let new_image = NewImage {
        img: format!("{slug}.{ext}"),
        slug,
        alt: form.alt.0,
    };
    let path = app.upload_dir.join(&new_image.img);

    let mut conn = app.conn().await?;

    let image = insert_into(images::table)
        .values(new_image)
        .returning(Image::as_returning())
        .get_result(&mut *conn)
        .map_err(db_err)?;

    if let Err(err) = tokio::fs::copy(form.file.file.path(), &path).await {
        error!("Failed to store image at {path:?}: {err}");
        diesel::delete(images::table.find(image.id))
            .execute(&mut *conn)
            .map_err(db_err)?;
        return Err(ErrorInternalServerError(err));
    }

    info!("Uploaded image '{}'", image.slug);

    Ok(ImageItem { image })
}

#[get("/image/{slug}")]
async fn get_image(app: web::Data<AppState>, slug: web::Path<String>) -> Result<NamedFile, Error> {
    let img = {
        let mut conn = app.conn().await?;

        images::table
            .filter(images::slug.eq(slug.as_str()))
            .select(images::img)
            .first::<String>(&mut *conn)
            .map_err(db_err)?
    };

    Ok(NamedFile::open(app.upload_dir.join(img))?)
}

#[post("/images/{slug}/delete")]
async fn delete_image(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    slug: web::Path<String>,
) -> Result<HttpResponse, Error> {
    let mut conn = app.conn().await?;

    let img = diesel::delete(images::table.filter(images::slug.eq(slug.as_str())))
        .returning(images::img)
        .get_result::<String>(&mut *conn)
        .map_err(db_err)?;

    if let Err(err) = tokio::fs::remove_file(app.upload_dir.join(img)).await {
        error!("Failed to remove image file: {err}");
    }

    info!("Deleted image '{slug}'");

    Ok(HttpResponse::Ok().finish())
}

const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

const CSP: &str ="default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

pub const CSP_PREVIEW: &str = "default-src 'self'; script-src 'self' https://neelzee.github.io https://esm.sh 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'self' https://neelzee.github.io https://esm.sh https://cdn.jsdelivr.net; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'self'";
pub const CSP_INLINE_SCRIPTS: &str = "default-src 'self'; script-src 'self' https://neelzee.github.io https://esm.sh 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'self' https://neelzee.github.io https://esm.sh https://cdn.jsdelivr.net; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

fn not_found<B>(res: ServiceResponse<B>) -> actix_web::Result<ErrorHandlerResponse<B>> {
    let app = res.request().app_data::<web::Data<AppState>>().cloned();
    let htmx = res.request().headers().contains_key("hx-request");

    let Some(app) = app.filter(|_| !htmx) else {
        return Ok(ErrorHandlerResponse::Response(res.map_into_left_body()));
    };

    let body = NotFoundTemplate { site: app.site() }
        .render()
        .map_err(ErrorInternalServerError)?;
    let (req, _) = res.into_parts();
    let res = HttpResponse::NotFound()
        .content_type(ContentType::html())
        .body(body)
        .map_into_right_body();

    Ok(ErrorHandlerResponse::Response(ServiceResponse::new(req, res)))
}

const DEFAULTS: [(HeaderName, &str); 6] = [
    (CONTENT_SECURITY_POLICY, CSP),
    (STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
    (X_CONTENT_TYPE_OPTIONS, "nosniff"),
    (X_FRAME_OPTIONS, "DENY"),
    (REFERRER_POLICY, "strict-origin-when-cross-origin"),
    (
        HeaderName::from_static("permissions-policy"),
        "camera=(), microphone=(), geolocation=()",
    ),
];

async fn harden(
    req: ServiceRequest,
    next: Next<impl MessageBody>,
) -> Result<ServiceResponse<impl MessageBody>, Error> {
    let path = req.path().to_string();
    let mut res = next.call(req).await?;

    let cache = if path.starts_with("/static/htmx-") {
        Some("public, max-age=31536000, immutable")
    } else if path.starts_with("/static/")
        || path.starts_with("/image/")
        || path.starts_with("/files/") {
        Some("public, max-age=3600")
    } else {
        None
    };

    let is_success = res.status().is_success();

    let headers = res.headers_mut();

    if let Some(cache) = cache.filter(|_| is_success) {
        if !headers.contains_key(CACHE_CONTROL) {
            headers.insert(CACHE_CONTROL, HeaderValue::from_static(cache));
        }
    }

    // Uploaded files are public. The editor preview runs in an opaque-origin sandbox, where
    // fetching /files/*.wasm or importing /files/*.js needs CORS
    if path.starts_with("/files/") && is_success {
        headers.insert(
            HeaderName::from_static("access-control-allow-origin"),
            HeaderValue::from_static("*"),
        );
    }

    for (name, value) in DEFAULTS {
        if !headers.contains_key(&name) {
            headers.insert(name, HeaderValue::from_static(value));
        }
    }

    Ok(res)
}

fn required_env(name: &str) -> Result<String> {
    env::var(name).with_context(|| format!("Environment variable {name} has to be set"))
}

fn run_migrations(db_url: &str) -> Result<()> {
    let mut conn = PgConnection::establish(db_url).context("Failed to connect to the database")?;

    let applied = conn
        .run_pending_migrations(MIGRATIONS)
        .map_err(|err| anyhow!("Failed to run migrations: {err}"))?;

    for version in applied {
        info!("Applied migration {version}");
    }

    Ok(())
}

fn set_password(db_url: &str, username: &str) -> Result<()> {
    let password = rpassword::prompt_password("New password: ")?;

    if password.chars().count() < 12 {
        bail!("Use at least 12 characters");
    }

    if rpassword::prompt_password("Repeat password: ")? != password {
        bail!("The passwords don't match");
    }

    let hash = bcrypt::hash(&password, COST)?;
    let mut conn = PgConnection::establish(db_url).context("Failed to connect to the database")?;

    insert_into(admins::table)
        .values((a_dsl::username.eq(username), a_dsl::pswd.eq(&hash)))
        .on_conflict(a_dsl::username)
        .do_update()
        .set(a_dsl::pswd.eq(&hash))
        .execute(&mut conn)?;

    println!("Password set for '{username}'");

    Ok(())
}

#[actix_web::main]
async fn main() -> Result<()> {
    dotenv().ok();
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let db_url = required_env("DATABASE_URL")?;

    run_migrations(&db_url)?;

    let mut args = env::args().skip(1);
    if args.next().as_deref() == Some("set-password") {
        let username = args
            .next()
            .context("Usage: cv-webpage set-password <username>")?;
        return set_password(&db_url, &username);
    }

    #[cfg(debug_assertions)]
    if env::args().nth(1).as_deref() == Some("seed") {
        let upload_dir =
            PathBuf::from(env::var("UPLOAD_DIR").unwrap_or_else(|_| "uploads".to_string()));
        let mut conn = PgConnection::establish(&db_url)?;
        if env::args().nth(2).as_deref() != Some("--if-empty") || seed::is_empty(&mut conn)? {
            seed::seed(&mut conn, &upload_dir)?;
        }
        return Ok(());
    }

    let secret = required_env("JWT_SECRET")?;
    if secret.len() < 32 {
        bail!("JWT_SECRET has to be at least 32 characters, e.g. from `openssl rand -base64 48`");
    }

    let site_url = required_env("SITE_URL")?.trim_end_matches('/').to_string();
    if !site_url.starts_with("http://") && !site_url.starts_with("https://") {
        bail!("SITE_URL has to start with http:// or https://");
    }

    let upload_dir =
        PathBuf::from(env::var("UPLOAD_DIR").unwrap_or_else(|_| "uploads".to_string()));
    std::fs::create_dir_all(&upload_dir)?;
    let files_dir = upload_dir.join("files");
    std::fs::create_dir_all(&files_dir)?;
    info!("Storing uploads in {upload_dir:?}");

    let pool = Pool::builder()
        .max_size(8)
        .connection_timeout(Duration::from_secs(5))
        .build(ConnectionManager::<PgConnection>::new(&db_url))
        .context("Failed to connect to the database")?;

    let state = web::Data::new(AppState {
        pool,
        secret,
        upload_dir,
        site_url,
        login_limiter: LoginLimiter::default(),
        dummy_hash: bcrypt::hash("dummy", COST)?,
        started: std::time::Instant::now(),
        site: RwLock::new(Site::default()),
    });

    state.refresh_site(&mut *state.pool.get()?)?;

    info!("Listening on 127.0.0.1:8080");

    HttpServer::new(move || {
        App::new()
            .app_data(state.clone())
            .wrap(ErrorHandlers::new().handler(StatusCode::NOT_FOUND, not_found))
            .wrap(from_fn(harden))
            .wrap(Logger::default())
            .configure(blog::routes)
            .service(login_page)
            .service(login)
            .service(logout)
            .service(upload_image)
            .service(get_image)
            .service(delete_image)
            .service(admin::admin_page)
            .service(admin::status)
            .service(admin::status_fragment)
            .service(admin::add_link)
            .service(admin::delete_link)
            .service(admin::upload_cv)
            .service(admin::delete_cv)
            .service(admin::get_cv)
            .service(admin::upload_file)
            .service(admin::delete_file)
            .service(admin::create_key)
            .service(admin::delete_key)
            .service(actix_files::Files::new("/files", files_dir.clone()))
            .service(robots)
            .service(sitemap)
            .service(actix_files::Files::new("/static", "static"))
    })
    .bind(("127.0.0.1", 8080))?
    .run()
    .await?;

    Ok(())
}
