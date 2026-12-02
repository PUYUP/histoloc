-- Curated seed projects. Nothing is scanned until a sync_source job runs
-- (the API enqueues one for every source on startup when it has never been checked).

INSERT INTO repos (url, host) VALUES
    ('https://github.com/laravel/laravel.git',   'github.com'),
    ('https://github.com/laravel/framework.git', 'github.com'),
    ('https://github.com/chromium/chromium.git', 'github.com');

INSERT INTO projects (slug, name, description, curated, listed) VALUES
    ('laravel', 'Laravel', 'Laravel 1-3 (laravel/laravel, framework folder) and Laravel 4+ (laravel/framework)', true, true),
    ('laravel-skeleton', 'Laravel skeleton', 'Application skeleton laravel/laravel v4+', true, true),
    ('chromium', 'Chromium', 'chromium/src (GitHub mirror). Heavy repo: milestone tags only, low priority.', true, true);

-- Laravel 1-3: no v1/v2 tags exist, so daily samples before Laravel 4 (2013-05-28) cover them.
-- Framework code lived in system/ (1.x-2.x, to be verified by PoC) then laravel/ (3.x).
INSERT INTO sources (project_id, repo_id, series, path_prefixes, component_root, tag_pattern,
                     sample_daily, sample_until, include_head)
SELECT p.id, r.id, 'laravel-1-3', '{laravel,system}', '', '^v3\.', true, '2013-05-28', false
FROM projects p, repos r WHERE p.slug = 'laravel' AND r.url = 'https://github.com/laravel/laravel.git';

INSERT INTO sources (project_id, repo_id, series, component_root, tag_pattern, max_tags)
SELECT p.id, r.id, 'framework', 'src/Illuminate', '^v\d+\.', 0
FROM projects p, repos r WHERE p.slug = 'laravel' AND r.url = 'https://github.com/laravel/framework.git';

INSERT INTO sources (project_id, repo_id, series, tag_pattern, sample_daily, sample_since)
SELECT p.id, r.id, 'skeleton', '^v([4-9]|\d{2,})\.', true, '2013-05-28'
FROM projects p, repos r WHERE p.slug = 'laravel-skeleton' AND r.url = 'https://github.com/laravel/laravel.git';

-- Chromium: 40k+ tags (every build). PoC 2026-12-02: '^\d+\.0\.\d+\.0$' matches 7.7k canary
-- builds; first_per_major keeps one per milestone (~158). Daily sampling off until measured.
INSERT INTO sources (project_id, repo_id, series, tag_pattern, tag_select, max_tags, sample_daily, priority)
SELECT p.id, r.id, 'src', '^\d+\.0\.\d+\.0$', 'first_per_major', 0, false, -100
FROM projects p, repos r WHERE p.slug = 'chromium' AND r.url = 'https://github.com/chromium/chromium.git';
