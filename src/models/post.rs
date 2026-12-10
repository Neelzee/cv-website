use std::io::Write;
use chrono::{DateTime, Utc};
use diesel::{
    AsChangeset, Selectable,
    deserialize::{FromSql, FromSqlRow, Queryable},
    expression::AsExpression,
    pg::Pg,
    prelude::Insertable,
    serialize::{IsNull, ToSql},
};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd, html::push_html};
use serde::{Deserialize, Serialize};
use crate::basic2_highlights::highlight_b2;
use crate::schema::sql_types::Lang;

#[derive(Debug, Queryable, Selectable, Default)]
#[diesel(table_name = crate::schema::posts)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Post {
    pub id: i32,
    pub slug: String,
    pub title: String,
    pub short_description: String,
    pub language: Langauge,
    pub published: bool,
    pub css: Option<String>,
    pub js: Option<String>,
    pub admin_id: i32,
    pub project_id: Option<i32>,
    pub created: DateTime<Utc>,
}

impl Post {
    pub fn css_text(&self) -> &str {
        self.css.as_deref().unwrap_or_default()
    }

    pub fn js_text(&self) -> &str {
        self.js.as_deref().unwrap_or_default()
    }
}

/// One page of a post. A single-page post has one page without title or slug.
#[derive(Debug, Queryable, Selectable, Default)]
#[diesel(table_name = crate::schema::post_pages)]
#[diesel(check_for_backend(diesel::pg::Pg))]
pub struct Page {
    pub id: i32,
    pub post_id: i32,
    pub position: i32,
    pub title: Option<String>,
    pub slug: Option<String>,
    pub body: String,
    pub edited: Option<DateTime<Utc>>,
}

impl Page {
    pub fn render(&self) -> String {
        render_markdown(&self.body)
    }

    pub fn title_text(&self) -> &str {
        self.title.as_deref().unwrap_or_default()
    }
}

#[derive(Insertable)]
#[diesel(table_name = crate::schema::post_pages)]
pub struct NewPage {
    pub post_id: i32,
    pub position: i32,
    pub title: Option<String>,
    pub slug: Option<String>,
    pub body: String,
}

#[derive(
    Default, Debug, Clone, Copy, PartialEq, Eq, AsExpression, FromSqlRow, Serialize, Deserialize,
)]
#[diesel(sql_type = Lang)]
#[serde(rename_all = "lowercase")]
pub enum Langauge {
    #[default]
    No,
    En,
}

impl ToSql<Lang, Pg> for Langauge {
    fn to_sql<'b>(
        &'b self,
        out: &mut diesel::serialize::Output<'b, '_, Pg>,
    ) -> diesel::serialize::Result {
        out.write_all(match self {
            Langauge::No => b"no",
            Langauge::En => b"en",
        })?;
        Ok(IsNull::No)
    }
}

impl FromSql<Lang, Pg> for Langauge {
    fn from_sql(
        bytes: <Pg as diesel::backend::Backend>::RawValue<'_>,
    ) -> diesel::deserialize::Result<Self> {
        match bytes.as_bytes() {
            b"no" => Ok(Langauge::No),
            b"en" => Ok(Langauge::En),
            other => Err(format!("Unknown language: {}", String::from_utf8_lossy(other)).into()),
        }
    }
}

impl Langauge {
    pub fn value(&self) -> &'static str {
        match self {
            Langauge::No => "no",
            Langauge::En => "en",
        }
    }

    pub fn to_long(&self) -> String {
        match self {
            Langauge::No => "Norsk".to_string(),
            Langauge::En => "English".to_string(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::languages().into_iter().find(|l| l.value() == s)
    }

    pub fn languages() -> Vec<Self> {
        vec![
            Self::No,
            Self::En
        ]
    }
}

#[derive(Insertable, Default)]
#[diesel(table_name = crate::schema::posts)]
pub struct InsertPost {
    pub slug: String,
    pub title: String,
    pub short_description: String,
    pub language: Langauge,
    pub published: bool,
    pub css: Option<String>,
    pub js: Option<String>,
    pub admin_id: i32,
    pub project_id: Option<i32>,
}

/// `treat_none_as_null` so that clearing css/js/project in the edit form actually clears them.
#[derive(AsChangeset)]
#[diesel(table_name = crate::schema::posts, treat_none_as_null = true)]
pub struct PostChanges {
    pub slug: String,
    pub title: String,
    pub short_description: String,
    pub language: Langauge,
    pub published: bool,
    pub css: Option<String>,
    pub js: Option<String>,
    pub project_id: Option<i32>,
}

pub const OPTIONS: Options = Options::all();

pub fn render_markdown(post: &str) -> String {
    let mut in_b2 = false;
    let mut code = String::new();

    // `basic2` fences are buffered and replaced by one pre-highlighted Html event
    let events = Parser::new_ext(post, OPTIONS).filter_map(|ev| match ev {
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(lang))) if &*lang == "basic2" => {
            in_b2 = true;
            code.clear();
            None
        }
        Event::Text(t) if in_b2 => {
            code.push_str(&t);
            None
        }
        Event::End(TagEnd::CodeBlock) if in_b2 => {
            in_b2 = false;
            Some(Event::Html(highlight_b2(&code).into()))
        }
        other => Some(other),
    });

    let mut buf = String::new();
    push_html(&mut buf, events);
    buf
}

/// Lowercase, alphanumerics kept, everything else collapsed into single dashes.
pub fn slugify(title: &str) -> String {
    title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}