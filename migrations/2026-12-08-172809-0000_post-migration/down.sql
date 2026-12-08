-- This file should undo anything in `up.sql`
ALTER TABLE posts ADD COLUMN pinned BOOLEAN NOT NULL DEFAULT FALSE;
UPDATE posts SET pinned = TRUE WHERE id = (SELECT about_post_id FROM admin_settings);
DROP TABLE admin_settings;

ALTER TABLE posts DROP COLUMN project_id;
DROP TABLE project_tag_links;
DROP TABLE projects;

ALTER TABLE posts ADD COLUMN post TEXT, ADD COLUMN edited TIMESTAMPTZ;
UPDATE posts p SET
  post   = (SELECT string_agg(body, E'\n\n' ORDER BY position) FROM post_pages WHERE post_id = p.id),
  edited = (SELECT max(edited) FROM post_pages WHERE post_id = p.id);
ALTER TABLE posts ALTER COLUMN post SET NOT NULL;
DROP TABLE post_pages;

ALTER TABLE image_links RENAME COLUMN post_id TO project_id;

ALTER TABLE post_tag_links RENAME COLUMN post_id TO project_id;
ALTER SEQUENCE post_tag_links_id_seq RENAME TO project_tag_links_id_seq;
ALTER INDEX post_tag_links_pkey RENAME TO project_tag_links_pkey;
ALTER TABLE post_tag_links RENAME TO project_tag_links;

ALTER SEQUENCE tags_id_seq RENAME TO project_tags_id_seq;
ALTER INDEX tags_tag_key RENAME TO project_tags_tag_key;
ALTER INDEX tags_pkey RENAME TO project_tags_pkey;
ALTER TABLE tags RENAME TO project_tags;

ALTER SEQUENCE posts_id_seq RENAME TO projects_id_seq;
ALTER INDEX posts_slug_key RENAME TO projects_slug_key;
ALTER INDEX posts_pkey RENAME TO projects_pkey;
ALTER TABLE posts RENAME TO projects;
