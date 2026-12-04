package store

import (
	"context"
	"time"

	"github.com/jackc/pgx/v5"
)

// RiskReport shows which parts of a project depend on one person.
//
// Measured is who added source and test lines in the last two years of work:
//   - at most riskCap lines count per commit and component, so one import does not decide
//   - moved files count as nothing (histogram diff)
//   - a commit authored by an AI agent belongs to the first person it names as co-author
type RiskReport struct {
	Since      *time.Time      `json:"since"` // start of the period
	People     int64           `json:"people"`
	Half       int64           `json:"half"` // fewest people who together added half of the lines
	Components []RiskComponent `json:"components"`
	Small      int64           `json:"small"` // components with too little change to judge
}

type RiskComponent struct {
	Series    string       `json:"series"`
	Component string       `json:"component"`
	Lines     int64        `json:"lines"`
	People    int64        `json:"people"`
	Half      int64        `json:"half"`
	Last      time.Time    `json:"last"`
	Top       []RiskPerson `json:"top"` // up to three, most lines first
}

type RiskPerson struct {
	Name  string     `json:"name"`
	Login string     `json:"login,omitempty"`
	Lines int64      `json:"lines"`
	Last  *time.Time `json:"last"` // last commit anywhere in the project
}

const (
	riskCap      = 1000
	riskMinLines = 200
	riskMonths   = 24
	nobody       = "ai" // commits of an AI agent that name no person
)

func (s *Store) RiskReport(ctx context.Context, project int64) (*RiskReport, error) {
	r := &RiskReport{Components: []RiskComponent{}}
	src, err := s.sourceIDs(ctx, project)
	if err != nil {
		return nil, err
	}
	f := PeopleFilter{src: src}
	if err := s.DB.QueryRow(ctx, `WITH `+commitsCTE(f)+` SELECT max(committed_at) - make_interval(months => $5) FROM c`,
		project, nil, "", false, riskMonths).Scan(&r.Since); err != nil || r.Since == nil {
		return r, err
	}
	base := `WITH ` + commitsCTE(f) + `,
o AS (SELECT c.id, c.committed_at, COALESCE(CASE WHEN c.author_key NOT LIKE 'ai:%' THEN c.author_key END,
             (SELECT u.k FROM unnest(c.coauthor_keys) WITH ORDINALITY u(k, n) WHERE u.k NOT LIKE 'ai:%' AND u.k NOT LIKE 'bot:%' ORDER BY u.n LIMIT 1), 'ai') owner
        FROM c),
w AS (SELECT so.series, x.component, o.owner, sum(LEAST(x.lines, $5))::bigint lines, max(o.committed_at) last
        FROM (SELECT pair_id, component, sum(lines_added) lines FROM churn_stats
               WHERE pair_id IN (SELECT id FROM c) AND kind IN ('src', 'tests') GROUP BY 1, 2) x
        JOIN o ON o.id = x.pair_id JOIN churn_pairs p ON p.id = x.pair_id JOIN sources so ON so.id = p.source_id
       WHERE x.lines > 0 GROUP BY 1, 2, 3)`

	if err := s.DB.QueryRow(ctx, base+`, t AS (SELECT owner, sum(lines) l FROM w WHERE owner <> 'ai' GROUP BY 1),
k AS (SELECT row_number() OVER a n, sum(l) OVER a cum, sum(l) OVER () total, count(*) OVER () people FROM t WINDOW a AS (ORDER BY l DESC, owner))
SELECT COALESCE(max(people), 0), COALESCE(min(n) FILTER (WHERE cum * 2 >= total), 0) FROM k`,
		project, r.Since, "", false, riskCap).Scan(&r.People, &r.Half); err != nil {
		return nil, err
	}

	rows, err := s.DB.Query(ctx, base+`,
k AS (SELECT w.*, row_number() OVER a n, sum(lines) OVER a cum, sum(lines) OVER b total, count(*) FILTER (WHERE owner <> 'ai') OVER b people, max(last) OVER b comp_last
        FROM w WINDOW a AS (PARTITION BY series, component ORDER BY lines DESC, owner), b AS (PARTITION BY series, component))
SELECT series, component, max(total)::bigint, max(people), min(n) FILTER (WHERE cum * 2 >= total), max(comp_last),
       array_agg(owner ORDER BY n) FILTER (WHERE n <= 3), array_agg(lines ORDER BY n) FILTER (WHERE n <= 3)
  FROM k GROUP BY 1, 2 ORDER BY 3 DESC, 1, 2`, project, r.Since, "", false, riskCap)
	if err != nil {
		return nil, err
	}
	var owners [][]string
	keys := map[string]bool{}
	for rows.Next() {
		var c RiskComponent
		var top []string
		var lines []int64
		if err := rows.Scan(&c.Series, &c.Component, &c.Lines, &c.People, &c.Half, &c.Last, &top, &lines); err != nil {
			rows.Close()
			return nil, err
		}
		if c.Lines < riskMinLines {
			r.Small++
			continue
		}
		for i, k := range top {
			keys[k] = true
			c.Top = append(c.Top, RiskPerson{Lines: lines[i]})
		}
		owners = append(owners, top)
		r.Components = append(r.Components, c)
	}
	if rows.Close(); rows.Err() != nil {
		return nil, rows.Err()
	}

	people, err := s.riskPeople(ctx, project, f, keys)
	if err != nil {
		return nil, err
	}
	for i, top := range owners {
		for j, k := range top {
			p := people[k]
			if k == nobody {
				p.Name = "AI agent, no person named"
			}
			p.Lines = r.Components[i].Top[j].Lines
			r.Components[i].Top[j] = p
		}
	}
	return r, nil
}

// riskPeople returns the name used most often, the GitHub login and the last commit of each person.
func (s *Store) riskPeople(ctx context.Context, project int64, f PeopleFilter, keys map[string]bool) (map[string]RiskPerson, error) {
	list := make([]string, 0, len(keys))
	for k := range keys {
		list = append(list, k)
	}
	rows, err := s.DB.Query(ctx, `WITH `+commitsCTE(f)+`,
n AS (SELECT k, name, count(*) n, max(at) last FROM (
        SELECT author_key k, author_name name, committed_at at FROM c WHERE author_key = ANY($5)
        UNION ALL
        SELECT x.k, x.n, c.committed_at FROM c, unnest(c.coauthor_keys, c.coauthor_names) x(k, n) WHERE x.k = ANY($5)) u GROUP BY 1, 2)
SELECT n.k, (array_agg(n.name ORDER BY n.n DESC, n.name))[1], max(n.last), COALESCE(max(g.login), '')
  FROM n LEFT JOIN github_accounts g ON g.project_id = $1 AND g.author_key = n.k GROUP BY 1`, project, nil, "", false, list)
	if err != nil {
		return nil, err
	}
	out := map[string]RiskPerson{}
	var k string
	var p RiskPerson
	_, err = pgx.ForEachRow(rows, []any{&k, &p.Name, &p.Last, &p.Login}, func() error {
		out[k] = RiskPerson{Name: public(p.Name), Login: p.Login, Last: p.Last}
		p.Last = nil
		return nil
	})
	return out, err
}
