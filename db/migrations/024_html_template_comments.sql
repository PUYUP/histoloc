-- The HTML reader took "{#" for a Jinja comment even unclosed, and in Thymeleaf templates, whose
-- expressions are written ${#temporals.format(...)}: the rest of such a file counted as comment.
-- Only the HTML reader changed (also the text around ERB tags), so instead of a new memo version
-- for every file, its rows are forgotten and read again: the memo of every other language stays.
DELETE FROM blob_stats WHERE ver = 9 AND (language = 'HTML' OR language = 'Ruby HTML' OR language LIKE 'erb:%');
DELETE FROM blob_code_diff WHERE lang = 'HTML' OR lang = 'Ruby HTML' OR lang LIKE 'erb:%';
-- folder totals that hold such a file
DELETE FROM tree_stats WHERE ver = 9 AND (stats::text LIKE '%"HTML"%' OR stats::text LIKE '%"ERB"%');
