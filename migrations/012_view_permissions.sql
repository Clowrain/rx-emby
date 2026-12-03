ALTER TABLE virtual_libraries ADD COLUMN IF NOT EXISTS audience TEXT[] NOT NULL DEFAULT ARRAY['*'];

CREATE TABLE IF NOT EXISTS user_hidden_views (
    user_id VARCHAR(32) NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    view_id VARCHAR(48) NOT NULL,
    PRIMARY KEY (user_id, view_id)
);
CREATE INDEX IF NOT EXISTS idx_user_hidden_views_view ON user_hidden_views(view_id);

INSERT INTO user_hidden_views (user_id, view_id)
SELECT u.id, v.view_id
FROM users u
CROSS JOIN (
    SELECT view_id, name, FALSE AS smart
    FROM (VALUES ('lib_movie', '电影'), ('lib_tv', '电视剧'), ('lib_anime', '动漫'),
                 ('lib_doc', '纪录片'), ('lib_variety', '综艺')) AS base(view_id, name)
    UNION ALL
    SELECT 'lib_vlib_' || id, name, TRUE FROM virtual_libraries
) v
WHERE NOT u.is_admin
  AND NOT ('*' = ANY(u.allowed_categories))
  AND NOT (v.view_id = ANY(u.allowed_categories)
           OR v.name = ANY(u.allowed_categories)
           OR (v.smart AND 'vlib_*' = ANY(u.allowed_categories)))
ON CONFLICT DO NOTHING;
