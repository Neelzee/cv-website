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
use crate::highlight::{canonical, highlight};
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
    let mut lang: Option<String> = None;
    let mut code = String::new();

    let events = Parser::new_ext(post, OPTIONS).filter_map(|ev| match ev {
        Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
            // info string may carry extras ("rust,ignore", "py title=x"); the tag is the first word
            let tag = info.split(|c: char| c == ',' || c.is_whitespace()).next().unwrap_or("");
            if canonical(tag).is_some() {
                lang = Some(tag.to_owned());
                code.clear();
                None
            } else {
                Some(Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))))
            }
        }
        Event::Text(t) if lang.is_some() => {
            code.push_str(&t);
            None
        }
        Event::End(TagEnd::CodeBlock) if lang.is_some() => {
            let tag = lang.take().unwrap();
            highlight(&tag, &code).map(|h| Event::Html(h.into()))
        }
        other => Some(other),
    });

    let mut buf = String::new();
    push_html(&mut buf, events);
    buf
}

pub fn slugify(title: &str) -> String {
    title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}
