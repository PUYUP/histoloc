package server

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"html"
	"html/template"
	"net/url"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/gin-gonic/gin"
	"github.com/jackc/pgx/v5"

	"histoloc/api/internal/share"
	"histoloc/api/internal/store"
)

// Search engines and AI crawlers read the HTML as it is sent; most of them never run our
// JavaScript. So every page arrives with its title, description, canonical address, structured
// data (JSON-LD) and its main content as plain semantic HTML. The app hides that content
// (html.js #seo) and draws the page; it is the same content, so nothing is cloaked.

const (
	siteName    = "histoloc"
	siteTagline = "historical lines of code"
	siteAbout   = "Lines of code for every release and every day of a repository's history, with churn, contributors and hotspots. " +
		"Every line is counted once as code, comment, blank or text, each language by its own reader, and the total always equals git's."
)

// pageMeta is what search engines, AI crawlers and link previews read.
type pageMeta struct {
	title, description, path, image string
	noindex                         bool
	down                            bool          // the numbers could not be read: try again later, keep the page
	ld                              []any         // JSON-LD nodes of the page, beside the site's own
	body                            template.HTML // the page's content for readers without JavaScript
}

// seoTimeout bounds how long a page waits for numbers that are not cached yet; it is sent without them.
const seoTimeout = 1500 * time.Millisecond

func (s *Server) abs(path string) string { return s.Cfg.PublicURL + path }

func (s *Server) metaFor(ctx context.Context, u *url.URL) pageMeta {
	m := pageMeta{
		title:       siteName + " · " + siteTagline,
		description: "Lines of code for every release and every day of a repository's history, with churn, contributors and hotspots.",
		path:        u.EscapedPath(),
	}
	switch {
	case u.Path == "/" || u.Path == "":
		m.path = "/"
		s.homePage(ctx, &m)
	case strings.HasPrefix(u.Path, "/p/"), strings.HasPrefix(u.Path, "/report/"):
		s.projectPage(ctx, u, &m)
	case u.Path == "/compare":
		s.comparePage(ctx, u, &m)
	case u.Path == "/index":
		s.indexPage(ctx, &m)
	case u.Path == "/ai":
		m.title = "AI tools across tracked projects · histoloc"
		m.description = "Which AI coding tools are credited in the commits of well-known open source projects, and how their share changes over time."
		m.body = render(simpleTpl, map[string]any{"H1": "AI tools across tracked projects", "P": m.description})
		m.ld = append(m.ld, s.webPage(m), s.crumbs(m.path, "AI tools"))
	case u.Path == "/org":
		m.title = "Organizations & portfolios · histoloc"
		m.description = "The lines of code of whole organizations and portfolios: every tracked repository of an owner, added up."
		m.body = render(simpleTpl, map[string]any{"H1": "Organizations & portfolios", "P": m.description})
		m.ld = append(m.ld, s.webPage(m), s.crumbs(m.path, "Portfolios"))
	case strings.HasPrefix(u.Path, "/org/"):
		name := strings.Trim(strings.TrimPrefix(u.Path, "/org/"), "/")
		m.title = name + " · portfolio · histoloc"
		m.description = "Lines of code of every tracked repository of " + name + ", over time."
		m.body = render(simpleTpl, map[string]any{"H1": name, "P": m.description})
		m.ld = append(m.ld, s.webPage(m))
	case strings.HasPrefix(u.Path, "/s/"):
		s.snapshotPage(ctx, strings.Trim(strings.TrimPrefix(u.Path, "/s/"), "/"), &m)
	case u.Path == "/login", strings.HasPrefix(u.Path, "/u/"):
		// sign-in and personal pages are not for search results
		m.noindex = true
	default:
		m.noindex = true // the app shows "not found"
	}
	return m
}

func (s *Server) homePage(ctx context.Context, m *pageMeta) {
	m.title = siteName + " · " + siteTagline
	ps, _ := s.St.ListProjects(ctx)
	var items []any
	for i, p := range ps {
		items = append(items, map[string]any{"@type": "ListItem", "position": i + 1, "url": s.abs("/p/" + escapeSlug(p.Slug)), "name": p.Name})
	}
	m.ld = append(m.ld, map[string]any{
		"@type": "CollectionPage", "@id": s.abs("/") + "#page", "url": s.abs("/"), "name": m.title, "description": m.description,
		"isPartOf":   map[string]any{"@id": s.abs("/") + "#website"},
		"mainEntity": map[string]any{"@type": "ItemList", "name": "Tracked projects", "numberOfItems": len(ps), "itemListElement": items},
	})
	m.body = render(homeTpl, map[string]any{"About": siteAbout, "Projects": ps})
}

func (s *Server) projectPage(ctx context.Context, u *url.URL, m *pageMeta) {
	report := strings.HasPrefix(u.Path, "/report/")
	slug := strings.Trim(strings.TrimPrefix(strings.TrimPrefix(u.Path, "/report"), "/p"), "/")
	t, err := s.St.Headline(ctx, slug)
	if err != nil {
		m.noindex, m.down = true, !errors.Is(err, pgx.ErrNoRows)
		return
	}
	l := t.Latest
	esc := escapeSlug(t.Slug)
	m.title = fmt.Sprintf("%s: %s lines of code", t.Name, share.Comma(l.Code))
	// the numbers first, as on a snapshot: what a searcher wants to see in the result
	m.description = fmt.Sprintf("%s today: %s lines of code, %s comment lines, %s blank lines and %s lines of text in %s files. %s",
		t.Name, share.Comma(l.Code), share.Comma(l.Comment), share.Comma(l.Blank), share.Comma(l.Text), share.Comma(l.Files),
		blurb(t.Name, t.Slug, t.Description))
	// apps keep pictures by address for a long time: a new size is a new address
	m.image = fmt.Sprintf("/og/p/%s.png?v=%d", esc, l.Code)
	m.path = "/p/" + esc
	if report {
		m.path = "/report/" + esc
		m.title = t.Name + ": code report"
	}

	// the history is cached for every project worth a search; a page does not wait long for it
	var first, last *store.TimelinePoint
	tctx, cancel := context.WithTimeout(ctx, seoTimeout)
	if tl, err := s.timelineResult(tctx, slug); err == nil && len(tl.Points) > 0 {
		first, last = &tl.Points[0], &tl.Points[len(tl.Points)-1]
	}
	cancel()

	repo := ""
	if strings.Count(t.Slug, "/") >= 2 && strings.Contains(strings.SplitN(t.Slug, "/", 2)[0], ".") {
		repo = "https://" + t.Slug // host/owner/name
	}
	measured := []any{}
	for _, v := range []struct {
		name string
		n    int64
		desc string
	}{
		{"Lines of code", l.Code, "lines a program runs: not comments, blank lines or text"},
		{"Comment lines", l.Comment, "lines the program runs the same without"},
		{"Blank lines", l.Blank, ""},
		{"Text lines", l.Text, "lines of files that are no program, such as prose and data"},
		{"Files", l.Files, ""},
	} {
		pv := map[string]any{"@type": "PropertyValue", "name": v.name, "value": v.n}
		if v.desc != "" {
			pv["description"] = v.desc
		}
		measured = append(measured, pv)
	}
	ds := map[string]any{
		"@type": "Dataset", "@id": s.abs(m.path) + "#dataset", "url": s.abs("/p/" + esc),
		"name":                t.Name + " lines of code history",
		"description":         m.description,
		"keywords":            []string{"lines of code", "LOC", "code churn", "software metrics", t.Name},
		"creator":             map[string]any{"@id": s.abs("/") + "#organization"},
		"publisher":           map[string]any{"@id": s.abs("/") + "#organization"},
		"isAccessibleForFree": true,
		"license":             dataLicense,
		"variableMeasured":    measured,
		"distribution": map[string]any{
			"@type": "DataDownload", "encodingFormat": "application/json",
			"contentUrl": s.abs("/api/timeline?slug=" + url.QueryEscape(t.Slug)),
		},
	}
	ds["abstract"] = blurb(t.Name, t.Slug, t.Description)
	if s.Cfg.PublicURL != "" {
		ds["image"] = s.abs(m.image)
	}
	if first != nil {
		ds["temporalCoverage"] = first.At.UTC().Format("2006-01-02") + "/" + last.At.UTC().Format("2006-01-02")
		ds["dateModified"] = last.At.UTC().Format(time.RFC3339)
	}
	if repo != "" {
		ds["about"] = map[string]any{"@type": "SoftwareSourceCode", "name": t.Name, "codeRepository": repo}
		ds["isBasedOn"] = repo
	}
	m.ld = append(m.ld, ds, s.crumbs("/p/"+esc, t.Name))

	data := map[string]any{
		"Name": t.Name, "Description": blurb(t.Name, t.Slug, t.Description), "Slug": t.Slug, "Esc": template.URL(esc), "Repo": template.URL(repo),
		"RepoText": t.Slug, "Report": report,
		"Code": share.Comma(l.Code), "Comment": share.Comma(l.Comment), "Blank": share.Comma(l.Blank),
		"Text": share.Comma(l.Text), "Files": share.Comma(l.Files), "Total": share.Comma(l.Code + l.Comment + l.Blank + l.Text),
	}
	if first != nil {
		data["From"], data["To"] = first.At.UTC().Format("2 January 2006"), last.At.UTC().Format("2 January 2006")
		data["FromISO"], data["ToISO"] = first.At.UTC().Format("2006-01-02"), last.At.UTC().Format("2006-01-02")
		data["FirstCode"], data["LastCode"] = share.Comma(first.Code), share.Comma(last.Code)
	}
	m.body = render(projectTpl, data)
}

func (s *Server) comparePage(ctx context.Context, u *url.URL, m *pageMeta) {
	type row struct{ Name, Esc, Code string }
	var names, sizes []string
	var rows []row
	q := url.Values{}
	var code int64
	for _, slug := range compareSlugs(u.Query()) {
		if t, err := s.St.Headline(ctx, slug); err == nil {
			names, sizes = append(names, t.Name), append(sizes, t.Name+" "+share.Comma(t.Latest.Code))
			rows = append(rows, row{t.Name, escapeSlug(t.Slug), share.Comma(t.Latest.Code)})
			q.Add("p", t.Slug)
			code += t.Latest.Code
		}
	}
	m.title, m.description = "Compare projects · histoloc", "Compare the size of up to three projects over time."
	h1 := "Compare projects"
	if len(names) > 0 {
		h1 = strings.Join(names, " vs ")
		m.title = h1 + ": lines of code"
		m.description = "Lines of code today: " + strings.Join(sizes, ", ") + ". See how they grew."
		if u.Query().Get("from") == "start" {
			q.Set("from", "start")
		}
		m.path += "?" + q.Encode()
		m.image = fmt.Sprintf("/og/compare.png?%s&v=%d", q.Encode(), code)
	}
	m.ld = append(m.ld, s.webPage(*m), s.crumbs(m.path, h1))
	m.body = render(compareTpl, map[string]any{"H1": h1, "P": m.description, "Rows": rows})
}

func (s *Server) indexResult(ctx context.Context) (*store.IndexReport, error) {
	r, err := s.cache.get(ctx, 0, "home|index", func(ctx context.Context) (any, error) { return s.St.WeeklyIndex(ctx) })
	if err != nil {
		return nil, err
	}
	return r.(*store.IndexReport), nil
}

func (s *Server) indexPage(ctx context.Context, m *pageMeta) {
	m.title = "Weekly LOC Index · histoloc"
	m.description = "Open source projects ranked by net code of their commits in the last 7 days: code lines added minus code lines deleted. " +
		"Only real code counts: comments, blank lines, text and docs do not."
	type row struct {
		Rank                     int
		Name, Esc                string
		Added, Deleted, Net, LOC string
	}
	var rows []row
	var items []any
	tctx, cancel := context.WithTimeout(ctx, seoTimeout)
	defer cancel()
	if r, err := s.indexResult(tctx); err == nil {
		for _, it := range r.Items {
			esc := escapeSlug(it.Slug)
			rows = append(rows, row{it.Rank, it.Name, esc, "+" + share.Comma(it.Added), "−" + share.Comma(it.Deleted), signedComma(it.Gain), share.Comma(it.Code)})
			items = append(items, map[string]any{"@type": "ListItem", "position": it.Rank, "url": s.abs("/p/" + esc), "name": it.Name})
		}
	}
	page := s.webPage(*m)
	page["mainEntity"] = map[string]any{"@type": "ItemList", "name": "Weekly LOC Index", "itemListOrder": "https://schema.org/ItemListOrderDescending", "itemListElement": items}
	m.ld = append(m.ld, page, s.crumbs(m.path, "Weekly LOC Index"))
	m.body = render(indexTpl, map[string]any{"P": m.description, "Rows": rows})
}

// blurb is a project's description, or one made from its repository's name when it has none, so a
// search result still says what the repository is: "swift (swiftlang/swift on GitHub): its source code
// counted line by line ...".
func blurb(name, slug, desc string) string {
	if d := strings.Join(strings.Fields(desc), " "); d != "" {
		return d
	}
	parts := strings.Split(slug, "/")
	where := ""
	if len(parts) >= 3 {
		host := map[string]string{"github.com": "GitHub", "gitlab.com": "GitLab", "codeberg.org": "Codeberg", "bitbucket.org": "Bitbucket"}[parts[0]]
		if host == "" {
			host = parts[0]
		}
		where = " (" + strings.Join(parts[1:], "/") + " on " + host + ")"
	}
	return name + where + ": its source code counted line by line, as code, comments, blank lines and text, for every release and every day of its history."
}

// snapshotLabel names a snapshot the way people search for it: "Swift 6.0.13", "Swift core 6.0.13",
// "Rust 2026-12-07"; HEAD is the latest state.
func snapshotLabel(sn *store.Snapshot) string {
	name := sn.Project.Name
	if sn.Series != "" && sn.Series != "main" && !strings.EqualFold(sn.Series, name) {
		name += " " + sn.Series
	}
	ref := sn.Ref
	if ref == "HEAD" {
		ref = "latest"
	}
	return name + " " + ref
}

func (s *Server) snapshotPage(ctx context.Context, idText string, m *pageMeta) {
	id, err := strconv.ParseInt(idText, 10, 64)
	if err != nil {
		m.noindex = true
		return
	}
	sn, err := s.St.GetSnapshot(ctx, id)
	if err != nil || len(sn.Stats) == 0 {
		m.noindex = true // unknown, or not counted yet
		m.down = err != nil && !errors.Is(err, pgx.ErrNoRows)
		return
	}
	var t store.Totals
	type lang struct {
		Name                             string
		Files, Code, Comment, Blank, Txt int64
	}
	by := map[string]*lang{}
	for _, r := range sn.Stats {
		t.Files += r.Files
		t.Code += r.Code
		t.Comment += r.Comment
		t.Blank += r.Blank
		t.Text += r.Text
		l := by[r.Language]
		if l == nil {
			l = &lang{Name: r.Language}
			by[r.Language] = l
		}
		l.Files += r.Files
		l.Code += r.Code
		l.Comment += r.Comment
		l.Blank += r.Blank
		l.Txt += r.Text
	}
	langs := make([]*lang, 0, len(by))
	for _, l := range by {
		langs = append(langs, l)
	}
	sort.Slice(langs, func(i, j int) bool {
		a, b := langs[i], langs[j]
		if a.Code+a.Comment+a.Blank+a.Txt != b.Code+b.Comment+b.Blank+b.Txt {
			return a.Code+a.Comment+a.Blank+a.Txt > b.Code+b.Comment+b.Blank+b.Txt
		}
		return a.Name < b.Name
	})
	if len(langs) > 12 {
		langs = langs[:12]
	}

	label := snapshotLabel(sn)
	date := sn.At.UTC().Format("2006-01-02")
	when := sn.At.UTC().Format("2 January 2006")
	esc := escapeSlug(sn.Project.Slug)
	m.path = "/s/" + strconv.FormatInt(sn.ID, 10)
	m.title = label + " · " + date + " · histoloc"
	if sn.Ref == date {
		m.title = label + " · histoloc" // a daily snapshot is named by its date already
	}
	// the numbers first: they are what a searcher wants to see in the result
	m.description = fmt.Sprintf("%s (%s): %s lines of code, %s comment lines, %s blank lines and %s lines of text in %s files.",
		label, when, share.Comma(t.Code), share.Comma(t.Comment), share.Comma(t.Blank), share.Comma(t.Text), share.Comma(t.Files))
	m.description += " " + blurb(sn.Project.Name, sn.Project.Slug, sn.Project.Description)
	m.image = fmt.Sprintf("/og/p/%s.png?v=%d", esc, t.Code)

	measured := []any{
		map[string]any{"@type": "PropertyValue", "name": "Lines of code", "value": t.Code},
		map[string]any{"@type": "PropertyValue", "name": "Comment lines", "value": t.Comment},
		map[string]any{"@type": "PropertyValue", "name": "Blank lines", "value": t.Blank},
		map[string]any{"@type": "PropertyValue", "name": "Text lines", "value": t.Text},
		map[string]any{"@type": "PropertyValue", "name": "Files", "value": t.Files},
	}
	code := map[string]any{"@type": "SoftwareSourceCode", "name": sn.Project.Name}
	if sn.Kind != "daily" && sn.Ref != "HEAD" {
		code["version"] = sn.Ref
	}
	commitURL := ""
	if sn.Project.Repo != "" {
		code["codeRepository"] = sn.Project.Repo
		if strings.Contains(sn.Project.Repo, "github.com/") || strings.Contains(sn.Project.Repo, "gitlab.com/") {
			commitURL = sn.Project.Repo + "/commit/" + sn.Commit
		}
	}
	m.ld = append(m.ld, map[string]any{
		"@type": "Dataset", "@id": s.abs(m.path) + "#dataset", "url": s.abs(m.path),
		"name":                label + " lines of code",
		"description":         m.description,
		"temporalCoverage":    date,
		"dateModified":        sn.At.UTC().Format(time.RFC3339),
		"creator":             map[string]any{"@id": s.abs("/") + "#organization"},
		"isAccessibleForFree": true,
		"license":             dataLicense,
		"isPartOf":            map[string]any{"@id": s.abs("/p/"+esc) + "#dataset"},
		"about":               code,
		"variableMeasured":    measured,
		"distribution": map[string]any{"@type": "DataDownload", "encodingFormat": "application/json",
			"contentUrl": s.abs("/api/snapshots/" + strconv.FormatInt(sn.ID, 10))},
	}, s.crumbs("/p/"+esc, sn.Project.Name, m.path, label))

	m.body = render(snapshotTpl, map[string]any{
		"Label": label, "Name": sn.Project.Name, "Description": blurb(sn.Project.Name, sn.Project.Slug, sn.Project.Description), "Esc": template.URL(esc),
		"Date": date, "When": when, "Commit": sn.Commit, "CommitURL": template.URL(commitURL), "Repo": template.URL(sn.Project.Repo),
		"Code": share.Comma(t.Code), "Comment": share.Comma(t.Comment), "Blank": share.Comma(t.Blank), "Text": share.Comma(t.Text),
		"Files": share.Comma(t.Files), "Total": share.Comma(t.Code + t.Comment + t.Blank + t.Text), "Langs": langs,
	})
}

// dataLicense is what the counts on every Dataset page are published under:
// they are facts about public code, free to reuse without credit.
const dataLicense = "https://creativecommons.org/publicdomain/zero/1.0/"

func signedComma(n int64) string {
	if n > 0 {
		return "+" + share.Comma(n)
	}
	if n < 0 {
		return "−" + share.Comma(-n)
	}
	return "0"
}

func (s *Server) webPage(m pageMeta) map[string]any {
	return map[string]any{
		"@type": "WebPage", "@id": s.abs(m.path) + "#page", "url": s.abs(m.path), "name": m.title, "description": m.description,
		"isPartOf": map[string]any{"@id": s.abs("/") + "#website"},
	}
}

// crumbs: the site, then pairs of path and name down to the page.
func (s *Server) crumbs(pathName ...string) map[string]any {
	items := []any{map[string]any{"@type": "ListItem", "position": 1, "name": siteName, "item": s.abs("/")}}
	for i := 0; i+1 < len(pathName); i += 2 {
		items = append(items, map[string]any{"@type": "ListItem", "position": len(items) + 1, "name": pathName[i+1], "item": s.abs(pathName[i])})
	}
	return map[string]any{"@type": "BreadcrumbList", "itemListElement": items}
}

// siteLD describes the site itself; it is on every page.
func (s *Server) siteLD() []any {
	return []any{
		map[string]any{
			"@type": "WebSite", "@id": s.abs("/") + "#website", "url": s.abs("/"), "name": siteName,
			"alternateName": "Historical Lines of Code", "description": siteAbout, "inLanguage": "en",
			"publisher": map[string]any{"@id": s.abs("/") + "#organization"},
		},
		map[string]any{"@type": "Organization", "@id": s.abs("/") + "#organization", "name": siteName, "url": s.abs("/")},
	}
}

// withMeta adds the tags, the structured data and the content to index.html. Absolute addresses
// are required, so links and pictures need PUBLIC_URL.
func (s *Server) withMeta(index []byte, m pageMeta) []byte {
	var b strings.Builder
	tag := func(attr, name, content string) {
		fmt.Fprintf(&b, "<meta %s=\"%s\" content=\"%s\" />\n", attr, name, html.EscapeString(content))
	}
	fmt.Fprintf(&b, "<title>%s</title>\n", html.EscapeString(m.title))
	tag("name", "description", m.description)
	if m.noindex {
		tag("name", "robots", "noindex, follow")
	} else {
		tag("name", "robots", "index, follow, max-image-preview:large, max-snippet:-1")
	}
	tag("property", "og:type", "website")
	tag("property", "og:site_name", siteName)
	tag("property", "og:locale", "en_US")
	tag("property", "og:title", m.title)
	tag("property", "og:description", m.description)
	tag("name", "twitter:title", m.title)
	tag("name", "twitter:description", m.description)
	if s.Cfg.PublicURL != "" {
		if !m.noindex {
			fmt.Fprintf(&b, "<link rel=\"canonical\" href=\"%s\" />\n", html.EscapeString(s.abs(m.path)))
		}
		tag("property", "og:url", s.abs(m.path))
		if m.image != "" {
			tag("property", "og:image", s.abs(m.image))
			tag("property", "og:image:width", fmt.Sprint(share.W))
			tag("property", "og:image:height", fmt.Sprint(share.H))
			tag("property", "og:image:alt", m.title)
			tag("name", "twitter:card", "summary_large_image")
			tag("name", "twitter:image", s.abs(m.image))
		} else {
			tag("name", "twitter:card", "summary")
		}
		if !m.noindex {
			ld, _ := json.Marshal(map[string]any{"@context": "https://schema.org", "@graph": append(s.siteLD(), m.ld...)})
			// json.Marshal escapes <, > and &, so names cannot end the script
			fmt.Fprintf(&b, "<script type=\"application/ld+json\">%s</script>\n", ld)
		}
	}
	out := bytes.Replace(index, []byte("</head>"), []byte(b.String()+"</head>"), 1)
	if m.body != "" {
		out = bytes.Replace(out, []byte("<!--seo-->"), []byte(`<div id="seo">`+string(m.body)+`</div>`), 1)
	}
	return out
}

func render(t *template.Template, data any) template.HTML {
	var b bytes.Buffer
	if err := t.Execute(&b, data); err != nil {
		return ""
	}
	return template.HTML(b.String())
}

var (
	homeTpl = template.Must(template.New("home").Funcs(template.FuncMap{"comma": share.Comma, "blurb": blurb}).Parse(`<article>
<h1>histoloc: historical lines of code</h1>
<p>{{.About}}</p>
<h2>Tracked projects</h2>
<ul>{{range .Projects}}
<li><a href="/p/{{.Slug}}">{{.Name}}</a>{{if .Latest.Code}}: {{comma .Latest.Code}} lines of code{{end}}. {{blurb .Name .Slug .Description}}</li>{{end}}
</ul>
</article>`))
	projectTpl = template.Must(template.New("project").Parse(`<article>
<h1>{{.Name}}{{if .Report}}: code report{{else}}: lines of code over time{{end}}</h1>
{{if .Description}}<p>{{.Description}}</p>{{end}}
<p>{{.Name}} has {{.Code}} lines of code today. Beside them are {{.Comment}} comment lines, {{.Blank}} blank lines and {{.Text}} lines of text, in {{.Files}} files: {{.Total}} lines in all, as git counts them.</p>
<dl>
<dt>Lines of code</dt><dd>{{.Code}}</dd>
<dt>Comment lines</dt><dd>{{.Comment}}</dd>
<dt>Blank lines</dt><dd>{{.Blank}}</dd>
<dt>Text lines</dt><dd>{{.Text}}</dd>
<dt>Files</dt><dd>{{.Files}}</dd>
</dl>
{{if .From}}<p>Tracked from <time datetime="{{.FromISO}}">{{.From}}</time> ({{.FirstCode}} lines of code) to <time datetime="{{.ToISO}}">{{.To}}</time> ({{.LastCode}}).</p>{{end}}
<p>Code is what the program runs; comments are lines it runs the same without. Each language is read by its own reader, checked against the language's own tools.</p>
<nav aria-label="More about {{.Name}}"><ul>
<li><a href="/p/{{.Esc}}">Size, churn, contributors and hotspots</a></li>
<li><a href="/report/{{.Esc}}">Code report</a></li>
<li><a href="/compare?p={{.Slug}}">Compare with other projects</a></li>
{{if .Repo}}<li><a href="{{.Repo}}" rel="nofollow">Source repository: {{.RepoText}}</a></li>{{end}}
</ul></nav>
</article>`))
	indexTpl = template.Must(template.New("index").Parse(`<article>
<h1>Weekly LOC Index</h1>
<p>{{.P}}</p>
<table>
<caption>Net code of the last 7 days</caption>
<thead><tr><th scope="col">Rank</th><th scope="col">Project</th><th scope="col">Code added</th><th scope="col">Code deleted</th><th scope="col">Net code</th><th scope="col">Lines of code</th></tr></thead>
<tbody>{{range .Rows}}
<tr><td>{{.Rank}}</td><th scope="row"><a href="/p/{{.Esc}}">{{.Name}}</a></th><td>{{.Added}}</td><td>{{.Deleted}}</td><td>{{.Net}}</td><td>{{.LOC}}</td></tr>{{end}}
</tbody>
</table>
</article>`))
	compareTpl = template.Must(template.New("compare").Parse(`<article>
<h1>{{.H1}}</h1>
<p>{{.P}}</p>
{{if .Rows}}<ul>{{range .Rows}}<li><a href="/p/{{.Esc}}">{{.Name}}</a>: {{.Code}} lines of code</li>{{end}}</ul>{{end}}
</article>`))
	snapshotTpl = template.Must(template.New("snapshot").Funcs(template.FuncMap{"comma": share.Comma}).Parse(`<article>
<h1>{{.Label}}</h1>
<p>{{.Label}}, <time datetime="{{.Date}}">{{.When}}</time>: {{.Code}} lines of code, {{.Comment}} comment lines, {{.Blank}} blank lines and {{.Text}} lines of text in {{.Files}} files ({{.Total}} lines in all, as git counts them).</p>
{{if .Description}}<p>{{.Description}}</p>{{end}}
<dl>
<dt>Lines of code</dt><dd>{{.Code}}</dd>
<dt>Comment lines</dt><dd>{{.Comment}}</dd>
<dt>Blank lines</dt><dd>{{.Blank}}</dd>
<dt>Text lines</dt><dd>{{.Text}}</dd>
<dt>Files</dt><dd>{{.Files}}</dd>
<dt>Commit</dt><dd>{{if .CommitURL}}<a href="{{.CommitURL}}" rel="nofollow">{{.Commit}}</a>{{else}}{{.Commit}}{{end}}</dd>
</dl>
<table>
<caption>Lines by language</caption>
<thead><tr><th scope="col">Language</th><th scope="col">Code</th><th scope="col">Comments</th><th scope="col">Blank</th><th scope="col">Text</th><th scope="col">Files</th></tr></thead>
<tbody>{{range .Langs}}
<tr><th scope="row">{{.Name}}</th><td>{{comma .Code}}</td><td>{{comma .Comment}}</td><td>{{comma .Blank}}</td><td>{{comma .Txt}}</td><td>{{comma .Files}}</td></tr>{{end}}
</tbody>
</table>
<nav aria-label="More about {{.Name}}"><ul>
<li><a href="/p/{{.Esc}}">{{.Name}}: lines of code over time</a></li>
{{if .Repo}}<li><a href="{{.Repo}}" rel="nofollow">Source repository</a></li>{{end}}
</ul></nav>
</article>`))
	simpleTpl = template.Must(template.New("simple").Parse(`<article>
<h1>{{.H1}}</h1>
<p>{{.P}}</p>
</article>`))
)

// GET /robots.txt
func (s *Server) robots(c *gin.Context) {
	var b strings.Builder
	b.WriteString("# Search engines and AI crawlers are welcome. /api/ stays open: pages draw from it.\n")
	b.WriteString("User-agent: *\nAllow: /\nDisallow: /auth/\nDisallow: /login\nDisallow: /u/\n")
	if s.Cfg.PublicURL != "" {
		fmt.Fprintf(&b, "\nSitemap: %s\n", s.abs("/sitemap.xml"))
	}
	c.Header("Cache-Control", "public, max-age=86400")
	c.Data(200, "text/plain; charset=utf-8", []byte(b.String()))
}

// GET /sitemap.xml
func (s *Server) sitemap(c *gin.Context) {
	ps, err := s.St.ListProjects(c.Request.Context())
	if err != nil {
		fail(c, err)
		return
	}
	var b strings.Builder
	b.WriteString(`<?xml version="1.0" encoding="UTF-8"?>` + "\n" + `<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">` + "\n")
	loc := func(path string, mod *time.Time, freq string) {
		fmt.Fprintf(&b, "<url><loc>%s</loc>", html.EscapeString(s.abs(path)))
		if mod != nil {
			fmt.Fprintf(&b, "<lastmod>%s</lastmod>", mod.UTC().Format("2006-01-02"))
		}
		fmt.Fprintf(&b, "<changefreq>%s</changefreq></url>\n", freq)
	}
	loc("/", nil, "daily")
	loc("/index", nil, "daily")
	loc("/ai", nil, "weekly")
	loc("/org", nil, "weekly")
	loc("/compare", nil, "monthly")
	for _, p := range ps {
		esc := escapeSlug(p.Slug)
		loc("/p/"+esc, p.LatestAt, "daily")
		loc("/report/"+esc, p.LatestAt, "weekly")
	}
	// releases are what people search for ("Swift 6.0.13"); a sitemap holds at most 50,000 addresses
	if rs, err := s.St.ReleaseSnapshots(c.Request.Context(), 45000); err == nil {
		for _, r := range rs {
			loc("/s/"+strconv.FormatInt(r.ID, 10), &r.At, "monthly")
		}
	}
	b.WriteString("</urlset>\n")
	c.Header("Cache-Control", "public, max-age=3600")
	c.Data(200, "application/xml; charset=utf-8", []byte(b.String()))
}

// GET /llms.txt: the site in Markdown for language models (llmstxt.org).
func (s *Server) llms(c *gin.Context) {
	ps, err := s.St.ListProjects(c.Request.Context())
	if err != nil {
		fail(c, err)
		return
	}
	var b strings.Builder
	fmt.Fprintf(&b, "# %s\n\n> %s\n\n", siteName, siteAbout)
	b.WriteString("Lines are counted the way `git diff --numstat` counts them from an empty tree, so totals equal git's. " +
		"Each line is exactly one of: code (what the program runs), comment (lines it runs the same without, docstrings included), blank, or text (files that are no program). " +
		"\"Lines of code\" on this site always means code lines only.\n\n")
	b.WriteString("## Pages\n\n")
	fmt.Fprintf(&b, "- [Weekly LOC Index](%s): projects ranked by net code (code lines added − deleted) of their commits in the last 7 days\n", s.abs("/index"))
	fmt.Fprintf(&b, "- [AI tools](%s): AI coding tools credited in the commits of tracked projects\n", s.abs("/ai"))
	fmt.Fprintf(&b, "- [Compare](%s): up to three projects' size over time\n", s.abs("/compare"))
	fmt.Fprintf(&b, "- [Portfolios](%s): organizations' repositories added up\n\n", s.abs("/org"))
	b.WriteString("## Projects\n\n")
	for _, p := range ps {
		esc := escapeSlug(p.Slug)
		l := p.Latest
		fmt.Fprintf(&b, "- [%s](%s): %s lines of code, %s comment lines, %s blank, %s text, %s files",
			mdText(p.Name), s.abs("/p/"+esc), share.Comma(l.Code), share.Comma(l.Comment), share.Comma(l.Blank), share.Comma(l.Text), share.Comma(l.Files))
		fmt.Fprintf(&b, ". %s", mdText(blurb(p.Name, p.Slug, p.Description)))
		b.WriteString("\n")
	}
	b.WriteString("\n## Data\n\n")
	fmt.Fprintf(&b, "- Timeline of a project as JSON: %s\n", s.abs("/api/timeline?slug=<project>"))
	fmt.Fprintf(&b, "- Weekly index as JSON: %s\n", s.abs("/api/index"))
	c.Header("Cache-Control", "public, max-age=3600")
	c.Data(200, "text/markdown; charset=utf-8", []byte(b.String()))
}

// mdText keeps other people's text on one line and out of Markdown links.
func mdText(s string) string {
	s = strings.Join(strings.Fields(s), " ")
	return strings.NewReplacer("[", "(", "]", ")").Replace(s)
}
