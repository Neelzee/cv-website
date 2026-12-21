// @generated automatically by Diesel CLI.

pub mod sql_types {
    #[derive(diesel::query_builder::QueryId, Clone, diesel::sql_types::SqlType)]
    #[diesel(postgres_type(name = "lang"))]
    pub struct Lang;
}

diesel::table! {
    admin_settings (id) {
        id -> Bool,
        about_post_id -> Nullable<Int4>,
    }
}

diesel::table! {
    admins (id) {
        id -> Int4,
        username -> Text,
        pswd -> Nullable<Text>,
    }
}

diesel::table! {
    api_keys (id) {
        id -> Int4,
        name -> Text,
        hash -> Text,
        created -> Timestamptz,
    }
}

diesel::table! {
    image_links (id) {
        id -> Int4,
        image_id -> Int4,
        post_id -> Int4,
    }
}

diesel::table! {
    image_tag_links (id) {
        id -> Int4,
        tag_id -> Int4,
        image_id -> Int4,
    }
}

diesel::table! {
    image_tags (id) {
        id -> Int4,
        tag -> Text,
    }
}

diesel::table! {
    images (id) {
        id -> Int4,
        slug -> Text,
        alt -> Text,
        img -> Text,
    }
}

diesel::table! {
    post_pages (id) {
        id -> Int4,
        post_id -> Int4,
        position -> Int4,
        title -> Nullable<Text>,
        slug -> Nullable<Text>,
        body -> Text,
        edited -> Nullable<Timestamptz>,
    }
}

diesel::table! {
    post_tag_links (id) {
        id -> Int4,
        tag_id -> Int4,
        post_id -> Int4,
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use super::sql_types::Lang;

    posts (id) {
        id -> Int4,
        slug -> Text,
        title -> Text,
        short_description -> Text,
        js -> Nullable<Text>,
        css -> Nullable<Text>,
        published -> Bool,
        created -> Timestamptz,
        admin_id -> Int4,
        language -> Lang,
        project_id -> Nullable<Int4>,
    }
}

diesel::table! {
    project_tag_links (id) {
        id -> Int4,
        tag_id -> Int4,
        project_id -> Int4,
    }
}

diesel::table! {
    projects (id) {
        id -> Int4,
        slug -> Text,
        title -> Text,
        short_description -> Text,
        body -> Text,
        js -> Nullable<Text>,
        css -> Nullable<Text>,
        published -> Bool,
        created -> Timestamptz,
    }
}

diesel::table! {
    site_links (id) {
        id -> Int4,
        label -> Text,
        url -> Text,
    }
}

diesel::table! {
    tags (id) {
        id -> Int4,
        tag -> Text,
    }
}

diesel::joinable!(admin_settings -> posts (about_post_id));
diesel::joinable!(image_links -> images (image_id));
diesel::joinable!(image_links -> posts (post_id));
diesel::joinable!(image_tag_links -> image_tags (tag_id));
diesel::joinable!(image_tag_links -> images (image_id));
diesel::joinable!(post_pages -> posts (post_id));
diesel::joinable!(post_tag_links -> posts (post_id));
diesel::joinable!(post_tag_links -> tags (tag_id));
diesel::joinable!(posts -> admins (admin_id));
diesel::joinable!(posts -> projects (project_id));
diesel::joinable!(project_tag_links -> projects (project_id));
diesel::joinable!(project_tag_links -> tags (tag_id));

diesel::allow_tables_to_appear_in_same_query!(
    admin_settings,
    admins,
    api_keys,
    image_links,
    image_tag_links,
    image_tags,
    images,
    post_pages,
    post_tag_links,
    posts,
    project_tag_links,
    projects,
    site_links,
    tags,
);
