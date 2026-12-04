-- Life of code for repositories with more than 100,000 commits: raise life_max for a source to
-- switch it on (Chromium: a day or so of downloads, in slices; see README).
ALTER TABLE sources
    ADD COLUMN life_max int NOT NULL DEFAULT 100000,
    -- directories that count as the project's own code although a rule calls them vendor
    ADD COLUMN life_own text[] NOT NULL DEFAULT '{}',
    ADD COLUMN life_at  timestamptz;   -- when life_head was computed; big ones once a day

UPDATE sources SET life_own = '{third_party/blink/renderer,third_party/blink/public,third_party/blink/common,third_party/WebKit/Source,third_party/WebKit/public,third_party/WebKit/WebCore,third_party/WebKit/WebKit,third_party/WebKit/WebKit2,third_party/WebKit/JavaScriptCore}'
 WHERE repo_id IN (SELECT id FROM repos WHERE url = 'https://github.com/chromium/chromium.git');
