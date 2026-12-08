-- Your SQL goes here
ALTER TABLE projects RENAME TO posts;

ALTER
INDEX projects_pkey RENAME TO posts_pkey;

ALTER
INDEX projects_slug_key RENAME TO posts_slug_key;

ALTER
SEQUENCE projects_id_seq RENAME TO posts_id_seq;

ALTER TABLE project_tags RENAME TO tags;

ALTER
INDEX project_tags_pkey RENAME TO tags_pkey;

ALTER
INDEX project_tags_tag_key RENAME TO tags_tag_key;

ALTER
SEQUENCE project_tags_id_seq RENAME TO tags_id_seq;

ALTER TABLE project_tag_links RENAME TO post_tag_links;

ALTER
INDEX project_tag_links_pkey RENAME TO post_tag_links_pkey;

ALTER
SEQUENCE project_tag_links_id_seq RENAME TO post_tag_links_id_seq;

ALTER TABLE post_tag_links RENAME COLUMN project_id TO post_id;

ALTER TABLE image_links RENAME COLUMN project_id TO post_id;

CREATE TABLE post_pages (
  id SERIAL PRIMARY KEY,
  post_id INTEGER NOT NULL REFERENCES posts (id) ON DELETE CASCADE,
  position INTEGER NOT NULL,
  title TEXT,
  slug TEXT,
  body TEXT NOT NULL,
  edited TIMESTAMPTZ,
  UNIQUE (post_id, position),
  UNIQUE (post_id, slug)
);

INSERT INTO
  post_pages (post_id, position, body, edited)
SELECT
  id,
  0,
  post,
  edited
FROM
  posts;

ALTER TABLE posts
DROP COLUMN post,
DROP COLUMN edited;

CREATE TABLE projects (
  id SERIAL PRIMARY KEY,
  slug TEXT NOT NULL UNIQUE,
  title TEXT NOT NULL,
  short_description TEXT NOT NULL,
  body TEXT NOT NULL,
  js TEXT,
  css TEXT,
  published BOOLEAN NOT NULL DEFAULT FALSE,
  created TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE TABLE project_tag_links (
  id SERIAL PRIMARY KEY,
  tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE
);
ALTER TABLE posts ADD COLUMN project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL;

CREATE TABLE admin_settings (
  id BOOLEAN PRIMARY KEY DEFAULT TRUE CHECK (id),
  about_post_id INTEGER REFERENCES posts(id) ON DELETE SET NULL
);

INSERT INTO admin_settings (about_post_id)
  (SELECT id FROM posts WHERE pinned ORDER BY created DESC LIMIT 1);
ALTER TABLE posts DROP COLUMN pinned;
