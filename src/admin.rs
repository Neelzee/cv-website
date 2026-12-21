use crate::{
    AppState, CookieAdmin, ProjectWriter, db_err, hash_key,
    models::{NewSiteLink, SiteLink},
    redirect,
    schema::{api_keys, images, posts, site_links},
    templates::views::{AdminStatusTemplate, AdminTemplate},
};
use actix_files::NamedFile;
use actix_multipart::form::{MultipartForm, tempfile::TempFile};
use actix_web::{
    Error, HttpResponse,
    error::{ErrorBadRequest, ErrorInternalServerError},
    get,
    http::header::{ContentDisposition, DispositionParam, DispositionType},
    post,
    web::{self, Form},
};
use diesel::{ExpressionMethods, QueryDsl, RunQueryDsl, SelectableHelper, dsl::insert_into};
use log::{error, info};
use serde::{Deserialize, Serialize};
use std::io::Read;

const MAX_CV_BYTES: usize = 10 * 1024 * 1024;
const MAX_FILE_BYTES: usize = 50 * 1024 * 1024;
const FILE_EXTENSIONS: [&str; 16] = [
    "pdf", "txt", "zip", "json", "csv", "png", "jpg", "jpeg", "gif", "webp", "avif", "mp4",
    "webm", "mp3", "wasm", "js",
];
const URL_SCHEMES: [&str; 3] = ["https://", "http://", "mailto:"];

pub fn load_links(conn: &mut diesel::PgConnection) -> diesel::QueryResult<Vec<SiteLink>> {
    site_links::table
        .select(SiteLink::as_select())
        .order(site_links::id)
        .load(conn)
}

#[derive(Debug, Serialize)]
pub struct Status {
    pub commit: &'static str,
    pub commit_subject: &'static str,
    pub version: &'static str,
    pub profile: &'static str,
    pub uptime_seconds: u64,
    pub uptime: String,
    pub database: String,
    pub projects: i64,
    pub drafts: i64,
    pub images: i64,
}

fn human_duration(secs: u64) -> String {
    let (d, h, m, s) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    match (d, h, m) {
        (0, 0, 0) => format!("{s}s"),
        (0, 0, _) => format!("{m}m {s}s"),
        (0, _, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h {m}m"),
    }
}

async fn collect_status(app: &AppState) -> Status {
    let uptime_seconds = app.started.elapsed().as_secs();

    let counts = async {
        let mut conn = app.conn().await.map_err(|e| e.to_string())?;
        let total: i64 = posts::table
            .count()
            .get_result(&mut *conn)
            .map_err(|e| e.to_string())?;
        let published: i64 = posts::table
            .filter(posts::published.eq(true))
            .count()
            .get_result(&mut *conn)
            .map_err(|e| e.to_string())?;
        let images: i64 = images::table
            .count()
            .get_result(&mut *conn)
            .map_err(|e| e.to_string())?;
        Ok::<_, String>((total, published, images))
    }
    .await;

    let (database, projects, drafts, images) = match counts {
        Ok((total, published, images)) => ("ok".to_string(), published, total - published, images),
        Err(err) => (format!("error: {err}"), 0, 0, 0),
    };

    Status {
        commit: env!("GIT_HASH"),
        commit_subject: env!("GIT_SUBJECT"),
        version: env!("CARGO_PKG_VERSION"),
        profile: if cfg!(debug_assertions) { "debug" } else { "release" },
        uptime_seconds,
        uptime: human_duration(uptime_seconds),
        database,
        projects,
        drafts,
        images,
    }
}

#[get("/status")]
pub async fn status(_auth: ProjectWriter, app: web::Data<AppState>) -> HttpResponse {
    HttpResponse::Ok()
        .insert_header(("Cache-Control", "no-store"))
        .json(collect_status(&app).await)
}

#[get("/admin/status-fragment")]
pub async fn status_fragment(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
) -> AdminStatusTemplate {
    AdminStatusTemplate {
        status: collect_status(&app).await,
    }
}

#[get("/admin")]
pub async fn admin_page(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
) -> Result<AdminTemplate, Error> {
    let mut conn = app.conn().await?;

    let posts = posts::table
        .filter(posts::published.eq(true))
        .order(posts::title)
        .select((posts::id, posts::title))
        .load::<(i32, String)>(&mut *conn)
        .map_err(db_err)?;
    let about_id = crate::blog::about_post_id(&mut conn)
        .map_err(db_err)?
        .unwrap_or(0);
    let api_keys = api_keys::table
        .order(api_keys::id)
        .select((api_keys::id, api_keys::name, api_keys::created))
        .load::<(i32, String, chrono::DateTime<chrono::Utc>)>(&mut *conn)
        .map_err(db_err)?;
    drop(conn);

    let files = list_files(&app.files_dir()).await;

    Ok(AdminTemplate {
        site: app.site(),
        files,
        status: collect_status(&app).await,
        posts,
        about_id,
        api_keys,
    })
}

#[derive(Debug, Deserialize)]
pub struct LinkForm {
    label: String,
    url: String,
}

#[post("/admin/links")]
pub async fn add_link(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    web::Form(form): Form<LinkForm>,
) -> Result<HttpResponse, Error> {
    let label = form.label.trim().to_string();
    let url = form.url.trim().to_string();

    if label.is_empty() {
        return Err(ErrorBadRequest("Label can't be empty"));
    }

    if !URL_SCHEMES.iter().any(|scheme| url.starts_with(scheme)) {
        return Err(ErrorBadRequest(format!(
            "URL has to start with one of {URL_SCHEMES:?}"
        )));
    }

    let mut conn = app.conn().await?;

    insert_into(site_links::table)
        .values(NewSiteLink {
            label: label.clone(),
            url,
        })
        .execute(&mut *conn)
        .map_err(db_err)?;

    info!("Added site link '{label}'");

    app.refresh_site(&mut conn).map_err(db_err)?;

    Ok(redirect("/admin"))
}

#[post("/admin/links/{id}/delete")]
pub async fn delete_link(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    id: web::Path<i32>,
) -> Result<HttpResponse, Error> {
    let mut conn = app.conn().await?;

    diesel::delete(site_links::table.find(*id))
        .execute(&mut *conn)
        .map_err(db_err)?;

    info!("Deleted site link {}", *id);

    app.refresh_site(&mut conn).map_err(db_err)?;

    Ok(redirect("/admin"))
}

#[derive(MultipartForm)]
pub struct CvForm {
    file: TempFile,
}

#[post("/admin/cv")]
pub async fn upload_cv(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    MultipartForm(form): MultipartForm<CvForm>,
) -> Result<HttpResponse, Error> {
    if form.file.size == 0 || form.file.size > MAX_CV_BYTES {
        return Err(ErrorBadRequest(
            "The CV has to be between 1 byte and 10 MiB",
        ));
    }

    let mut magic = [0u8; 5];
    std::fs::File::open(form.file.file.path())
        .and_then(|mut f| f.read_exact(&mut magic))
        .map_err(ErrorInternalServerError)?;

    if &magic != b"%PDF-" {
        return Err(ErrorBadRequest("That's not a PDF"));
    }

    let path = app.cv_path();
    let tmp = path.with_extension("pdf.tmp");

    let stored = tokio::fs::copy(form.file.file.path(), &tmp).await;
    let stored = match stored {
        Ok(_) => tokio::fs::rename(&tmp, &path).await,
        Err(err) => Err(err),
    };

    if let Err(err) = stored {
        error!("Failed to store CV at {path:?}: {err}");
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(ErrorInternalServerError(err));
    }

    info!("Uploaded CV ({} bytes)", form.file.size);

    let mut conn = app.conn().await?;
    app.refresh_site(&mut conn).map_err(db_err)?;

    Ok(redirect("/admin"))
}

#[post("/admin/cv/delete")]
pub async fn delete_cv(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
) -> Result<HttpResponse, Error> {
    match tokio::fs::remove_file(app.cv_path()).await {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            error!("Failed to remove CV: {err}");
            return Err(ErrorInternalServerError(err));
        }
    }

    info!("Deleted CV");

    let mut conn = app.conn().await?;
    app.refresh_site(&mut conn).map_err(db_err)?;

    Ok(redirect("/admin"))
}

#[get("/cv.pdf")]
pub async fn get_cv(app: web::Data<AppState>) -> Result<NamedFile, Error> {
    Ok(
        NamedFile::open(app.cv_path())?.set_content_disposition(ContentDisposition {
            disposition: DispositionType::Inline,
            parameters: vec![DispositionParam::Filename(
                "nils-michael-fitjar-cv.pdf".to_string(),
            )],
        }),
    )
}

async fn list_files(dir: &std::path::Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(mut entries) = tokio::fs::read_dir(dir).await {
        while let Ok(Some(entry)) = entries.next_entry().await {
            let is_file = entry.file_type().await.map(|t| t.is_file()).unwrap_or(false);
            if let (true, Some(name)) = (is_file, entry.file_name().to_str()) {
                if !name.ends_with(".tmp") {
                    names.push(name.to_string());
                }
            }
        }
    }
    names.sort();
    names
}

fn file_slug(name: &str) -> String {
    name.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

#[derive(MultipartForm)]
pub struct FileForm {
    name: Option<actix_multipart::form::text::Text<String>>,
    file: TempFile,
}

#[post("/admin/files")]
pub async fn upload_file(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    MultipartForm(form): MultipartForm<FileForm>,
) -> Result<HttpResponse, Error> {
    if form.file.size == 0 || form.file.size > MAX_FILE_BYTES {
        return Err(ErrorBadRequest(
            "The file has to be between 1 byte and 50 MiB",
        ));
    }

    let original = form.file.file_name.clone().unwrap_or_default();
    let (stem, ext) = original
        .rsplit_once('.')
        .map(|(stem, ext)| (stem.to_string(), ext.to_lowercase()))
        .ok_or_else(|| ErrorBadRequest("File needs an extension"))?;

    if !FILE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(ErrorBadRequest(format!(
            "Unsupported file type, expected one of {FILE_EXTENSIONS:?}"
        )));
    }

    let slug = file_slug(
        crate::non_empty(form.name.map(|n| n.0))
            .as_deref()
            .unwrap_or(&stem),
    );

    if slug.is_empty() {
        return Err(ErrorBadRequest("Name can't be empty"));
    }

    let dir = app.files_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(ErrorInternalServerError)?;

    let path = dir.join(format!("{slug}.{ext}"));
    let tmp = dir.join(format!("{slug}.{ext}.tmp"));

    let stored = tokio::fs::copy(form.file.file.path(), &tmp).await;
    let stored = match stored {
        Ok(_) => tokio::fs::rename(&tmp, &path).await,
        Err(err) => Err(err),
    };

    if let Err(err) = stored {
        error!("Failed to store file at {path:?}: {err}");
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err(ErrorInternalServerError(err));
    }

    info!("Uploaded file {path:?} ({} bytes)", form.file.size);

    Ok(redirect("/admin"))
}

#[derive(Debug, Deserialize)]
pub struct DeleteFileForm {
    name: String,
}

#[post("/admin/files/delete")]
pub async fn delete_file(
    _auth: ProjectWriter,
    app: web::Data<AppState>,
    web::Form(form): Form<DeleteFileForm>,
) -> Result<HttpResponse, Error> {
    // Only a bare file name is accepted, never a path
    let name = std::path::Path::new(&form.name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| *n == form.name && !n.starts_with('.'))
        .ok_or_else(|| ErrorBadRequest("Invalid file name"))?;

    match tokio::fs::remove_file(app.files_dir().join(name)).await {
        Ok(()) => info!("Deleted file {name}"),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => {
            error!("Failed to remove file {name}: {err}");
            return Err(ErrorInternalServerError(err));
        }
    }

    Ok(redirect("/admin"))
}

#[derive(Deserialize)]
pub struct KeyForm {
    name: String,
}

#[post("/admin/api-keys")]
pub async fn create_key(
    _auth: CookieAdmin,
    app: web::Data<AppState>,
    web::Form(form): Form<KeyForm>,
) -> Result<HttpResponse, Error> {
    let name = form.name.trim().to_string();
    if name.is_empty() {
        return Err(ErrorBadRequest("Name can't be empty"));
    }

    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(ErrorInternalServerError)?;
    let key = format!(
        "cvk_{}",
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
    );

    let mut conn = app.conn().await?;
    insert_into(api_keys::table)
        .values((api_keys::name.eq(&name), api_keys::hash.eq(hash_key(&key))))
        .execute(&mut *conn)
        .map_err(db_err)?;

    info!("Created API key '{name}'");

    Ok(HttpResponse::Ok()
        .insert_header(("Cache-Control", "no-store"))
        .content_type("text/html; charset=utf-8")
        .body(format!(
            "<!doctype html><meta charset=utf-8><title>API-nøkkel</title>\
             <p>Kopier nøkkelen no, han blir ikkje vist att:</p>\
             <pre>{key}</pre><p><a href=\"/admin\">Tilbake</a></p>"
        )))
}

#[post("/admin/api-keys/{id}/delete")]
pub async fn delete_key(
    _auth: CookieAdmin,
    app: web::Data<AppState>,
    id: web::Path<i32>,
) -> Result<HttpResponse, Error> {
    let mut conn = app.conn().await?;

    diesel::delete(api_keys::table.find(*id))
        .execute(&mut *conn)
        .map_err(db_err)?;

    info!("Revoked API key {}", *id);

    Ok(redirect("/admin"))
}
