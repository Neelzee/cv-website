use askama::Template;
use askama_web::WebTemplate;

use crate::models::{Site, post::Post};

/// Page 1 of the about post, already rendered
pub struct About {
    pub slug: String,
    pub html: String,
    pub has_more: bool,
}

#[derive(Template, WebTemplate)]
#[template(path = "index.html")]
pub struct Index {
    pub about: Option<About>,
    pub posts: Vec<Post>,
    pub site: Site,
    pub description: Option<String>,
}
