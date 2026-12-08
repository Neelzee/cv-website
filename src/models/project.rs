use diesel::{AsChangeset, Selectable, deserialize::Queryable, prelude::Insertable};

use super::post::render_markdown;

/// A group of posts with its own description and tags
#[derive(Debug, Queryable, Selectable, Default)]
#[diesel(table_name = crate::schema::projects)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Project {
    pub id: i32,
    pub slug: String,
    pub title: String,
    pub short_description: String,
    pub body: String,
    pub js: Option<String>,
    pub css: Option<String>,
    pub published: bool,
}

impl Project {
    pub fn render(&self) -> String {
        render_markdown(&self.body)
    }

    pub fn css_text(&self) -> &str {
        self.css.as_deref().unwrap_or_default()
    }

    pub fn js_text(&self) -> &str {
        self.js.as_deref().unwrap_or_default()
    }
}

#[derive(Insertable)]
#[diesel(table_name = crate::schema::projects)]
pub struct InsertProject {
    pub slug: String,
    pub title: String,
    pub short_description: String,
    pub body: String,
    pub js: Option<String>,
    pub css: Option<String>,
    pub published: bool,
}

#[derive(AsChangeset)]
#[diesel(table_name = crate::schema::projects, treat_none_as_null = true)]
pub struct ProjectChanges {
    pub slug: String,
    pub title: String,
    pub short_description: String,
    pub body: String,
    pub js: Option<String>,
    pub css: Option<String>,
    pub published: bool,
}
