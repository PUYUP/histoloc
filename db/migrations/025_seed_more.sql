-- More curated projects: git, Redis and its fork Valkey, Symfony, Rails, Aider.
-- All on line rules 2. Nothing is scanned until a sync_source job runs; the scheduler queues
-- one for every source that was never checked.
-- Tags: releases only (no rc/beta/alpha/dev), checked with git ls-remote on 2026-12-18:
--   git 609, Redis 295, Valkey 62, Symfony 792, Rails 363, Aider 180.
-- A repository someone already submitted keeps its row (and its user project); the memo is
-- shared, so counting it again here costs little.

INSERT INTO repos (url, host) VALUES
    ('https://github.com/git/git.git',          'github.com'),
    ('https://github.com/redis/redis.git',      'github.com'),
    ('https://github.com/valkey-io/valkey.git', 'github.com'),
    ('https://github.com/symfony/symfony.git',  'github.com'),
    ('https://github.com/rails/rails.git',      'github.com'),
    ('https://github.com/aider-ai/aider.git',   'github.com')
ON CONFLICT (url) DO NOTHING;

INSERT INTO projects (slug, name, description, curated, listed) VALUES
    ('git', 'Git', 'The git version control system (git/git), from its first commit in 2005', true, true),
    ('redis', 'Redis', 'Redis in-memory data store (redis/redis)', true, true),
    ('valkey', 'Valkey', 'Valkey (valkey-io/valkey), fork of Redis 7.2.4 made in 2024 after the licence change; history before the fork is Redis''s', true, true),
    ('symfony', 'Symfony', 'Symfony PHP framework (symfony/symfony), components from 2.0 on', true, true),
    ('rails', 'Ruby on Rails', 'Ruby on Rails (rails/rails), split into its frameworks: Active Record, Action Pack, ...', true, true),
    ('aider', 'Aider', 'Aider (Aider-AI/aider), an AI pair programmer whose commits credit the AI that wrote them', true, true)
ON CONFLICT (slug) DO NOTHING;

-- whole repository; top-level directories are components unless component_root says otherwise
INSERT INTO sources (project_id, repo_id, series, component_root, tag_pattern, max_tags, line_rules)
SELECT p.id, r.id, 'main', v.root, v.pattern, 0, 2
  FROM (VALUES
        ('git',     'https://github.com/git/git.git',          '',                      '^v\d+\.\d+\.\d+(\.\d+)?$'),
        ('redis',   'https://github.com/redis/redis.git',      '',                      '^\d+\.\d+\.\d+$'),
        ('valkey',  'https://github.com/valkey-io/valkey.git', '',                      '^\d+\.\d+\.\d+$'),
        -- as src/Illuminate for Laravel; Bundle, Bridge and Contracts show as (src/Symfony/...)
        ('symfony', 'https://github.com/symfony/symfony.git',  'src/Symfony/Component', '^v\d+\.\d+\.\d+$'),
        ('rails',   'https://github.com/rails/rails.git',      '',                      '^v\d+\.\d+\.\d+(\.\d+)?$'),
        ('aider',   'https://github.com/aider-ai/aider.git',   '',                      '^v\d+\.\d+\.\d+$')
       ) v(slug, url, root, pattern)
  JOIN projects p ON p.slug = v.slug
  JOIN repos r ON r.url = v.url
ON CONFLICT (project_id, repo_id, series) DO NOTHING;
