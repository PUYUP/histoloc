//! Churn: lines added / removed between two commits.
//!
//! 1. `git diff-tree` in the blobless mirror lists changed paths with old/new blob shas
//!    (no file contents needed)
//! 2. a blob that disappears from one path and appears unchanged at another = moved, 0 lines
//! 3. added/removed files: line totals from the blob memo; modified files: line diff
//!    (histogram, like git) memoized per (old sha, new sha)
//! 4. only blobs missing from both memos are fetched, then their packs are dropped
//! 5. per (component, kind, language): files A/D/M/moved, +lines, -lines, and exact
//!    net code/comment/blank deltas (tokei new - old)
//!
//! Path classification mirrors `scan::aggregate`, so churn and LOC use the same buckets.

use crate::classify::{self, BlobCounts, Counts, UNKNOWN_LANG};
use crate::git::{self, Oid, Scratch};
use crate::scan::{BlobRow, Memo};
use anyhow::{anyhow, Result};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// Bump when the line-diff algorithm changes.
pub const DIFF_VER: i32 = 1;

/// Bump when the code-diff algorithm changes (the readers' own version is part of the memo key).
pub const CODE_DIFF_VER: i32 = 1;

/// Diffs (two blobs each) per download round. All blobs of a round are in memory at once, and
/// files that change often are much larger than average.
const MAX_ROUND: usize = 2500;

pub trait DiffMemo {
    fn known_diffs(&mut self, keys: &[(Oid, Oid)]) -> Result<HashMap<(Oid, Oid), (i64, i64)>>;
    fn put_diffs(&mut self, rows: &[((Oid, Oid), (i64, i64))]) -> Result<()>;
    /// Code lines added/removed between two versions of a file read as `lang`, before reconciling.
    fn known_code_diffs(&mut self, keys: &[CodeKey]) -> Result<HashMap<CodeKey, (i64, i64)>>;
    fn put_code_diffs(&mut self, rows: &[(CodeKey, (i64, i64))]) -> Result<()>;
}

/// (old blob, new blob, language key)
pub type CodeKey = (Oid, Oid, String);

pub trait FullMemo: Memo + DiffMemo {}
impl<T: Memo + DiffMemo> FullMemo for T {}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Churn {
    pub files_added: i64,
    pub files_removed: i64,
    pub files_modified: i64,
    pub files_moved: i64,
    pub lines_added: i64,
    pub lines_removed: i64,
    pub code_added: i64,   // code lines among lines_added (a line that turned into code counts too)
    pub code_removed: i64, // code lines among lines_removed; code_added - code_removed = net_code
    pub net_code: i64,
    pub net_comment: i64,
    pub net_blank: i64,
    pub net_text: i64,
}

impl Churn {
    pub fn add(&mut self, o: &Churn) {
        self.files_added += o.files_added;
        self.files_removed += o.files_removed;
        self.files_modified += o.files_modified;
        self.files_moved += o.files_moved;
        self.lines_added += o.lines_added;
        self.lines_removed += o.lines_removed;
        self.code_added += o.code_added;
        self.code_removed += o.code_removed;
        self.net_code += o.net_code;
        self.net_comment += o.net_comment;
        self.net_blank += o.net_blank;
        self.net_text += o.net_text;
    }
}

pub type ChurnKey = (String, String, String); // component, kind, language

pub struct Pair {
    pub id: i64,
    pub new: Oid,
    pub base: Option<Oid>,
}

/// One changed file of one pair (kept for commits: hotspots are built from these).
pub struct FileChurn {
    pub path: String,
    pub component: String,
    pub kind: String,
    pub language: String,
    pub status: char, // A, D, M, R (moved here unchanged)
    pub added: i64,
    pub removed: i64,
}

pub struct ChurnOpts {
    pub path_prefixes: Vec<String>,
    pub component_root: String,
    pub markdown_docs: bool,
    pub fetch_batch: usize,
    pub max_blob_bytes: usize,
    pub rules: i32, // see scan::ScanOpts
}

/// Count lines added/removed between two file versions (histogram diff, like git).
pub fn line_diff(old: &[u8], new: &[u8]) -> (i64, i64) {
    use imara_diff::{sources::byte_lines, Algorithm, Diff, InternedInput};
    let input = InternedInput::new(byte_lines(old), byte_lines(new));
    let diff = Diff::compute(Algorithm::Histogram, &input);
    (diff.count_additions() as i64, diff.count_removals() as i64)
}

/// Code lines added and removed between two versions, given each version's line classes
/// (3 = code). A line both versions share counts when its class changes: kept text that a closed
/// comment turns back into code is added code. So added - removed is the change in code lines.
pub fn code_diff(old: &[u8], new: &[u8], old_cls: &[u8], new_cls: &[u8]) -> (i64, i64) {
    use imara_diff::{sources::byte_lines, Algorithm, Diff, InternedInput};
    let input = InternedInput::new(byte_lines(old), byte_lines(new));
    let diff = Diff::compute(Algorithm::Histogram, &input);
    let code = |cls: &[u8], i: usize| cls.get(i) == Some(&3);
    let (n_old, n_new) = (input.before.len(), input.after.len());
    let (mut added, mut removed) = (0, 0);
    let (mut i, mut j) = (0usize, 0usize);
    while i < n_old || j < n_new {
        if i < n_old && diff.is_removed(i as u32) {
            removed += code(old_cls, i) as i64;
            i += 1;
        } else if j < n_new && diff.is_added(j as u32) {
            added += code(new_cls, j) as i64;
            j += 1;
        } else if i < n_old && j < n_new {
            match (code(old_cls, i), code(new_cls, j)) {
                (true, false) => removed += 1,
                (false, true) => added += 1,
                _ => {}
            }
            i += 1;
            j += 1;
        } else {
            break; // cannot happen: kept lines pair up
        }
    }
    (added, removed)
}

/// Fit code lines added/removed to the exact counts, so added - removed = new code - old code even
/// where a line class and the file count disagree (rules 1, files too large to read).
pub fn reconcile(d: (i64, i64), old_code: i64, new_code: i64) -> (i64, i64) {
    let gap = (new_code - old_code) - (d.0 - d.1);
    if gap > 0 { (d.0 + gap, d.1) } else { (d.0, d.1 - gap) }
}

/// (component, kind) for a path relative to the source prefix; same rules as scan::aggregate.
pub fn classify_path(rel: &str, comp_segs: &[String]) -> (String, &'static str) {
    let segs: Vec<&str> = rel.split('/').collect();
    let (dirs, file) = segs.split_at(segs.len() - 1);
    let kind = dirs
        .iter()
        .find_map(|d| classify::dir_kind(d))
        .or_else(|| classify::file_kind(file[0]))
        .unwrap_or("src");
    let mut level = 0;
    while level < comp_segs.len() && level < dirs.len() && dirs[level] == comp_segs[level] {
        level += 1;
    }
    let comp = if level == comp_segs.len() {
        match dirs.get(level) {
            Some(d) => d.to_string(),
            None => "(root)".to_string(),
        }
    } else if level == dirs.len() {
        if level == 0 {
            "(top-level files)".to_string()
        } else {
            format!("({} files)", comp_segs[..level].join("/"))
        }
    } else {
        let mut p: Vec<&str> = comp_segs[..level].iter().map(String::as_str).collect();
        p.push(dirs[level]);
        format!("({})", p.join("/"))
    };
    (comp, kind)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum St {
    Added,
    Removed,
    Modified,
}

#[derive(Debug)]
struct Change {
    st: St,
    fixed: Option<&'static str>, // a link or submodule: one line of text for git, nothing to fetch
    old: Oid,
    new: Oid,
    rel: String,
}

const ZERO: Oid = [0; 20];

pub fn is_regular(mode: &[u8]) -> bool {
    matches!(mode, b"100644" | b"100755" | b"100664")
}

/// Parse `diff-tree --stdin -z --raw` output: "<new sha>\0" headers followed by
/// ":<old mode> <new mode> <old> <new> <status>\0<path>\0" entries.
fn parse_raw(out: &[u8], prefixes: &[String], rules: i32) -> Result<HashMap<Oid, Vec<Change>>> {
    let mut map: HashMap<Oid, Vec<Change>> = HashMap::new();
    let mut cur: Option<Oid> = None;
    let mut it = out.split(|&b| b == 0).peekable();
    while let Some(tok) = it.next() {
        let tok = tok.strip_prefix(b"\n").unwrap_or(tok);
        if tok.is_empty() {
            continue;
        }
        if tok[0] != b':' {
            cur = Some(git::oid_from_hex(std::str::from_utf8(tok)?)?);
            continue;
        }
        let path = it.next().ok_or_else(|| anyhow!("raw entry without path"))?;
        let meta: Vec<&[u8]> = tok[1..].split(|&b| b == b' ').collect();
        if meta.len() < 5 {
            continue;
        }
        let (om, nm) = (meta[0], meta[1]);
        let old = git::oid_from_hex(std::str::from_utf8(meta[2])?)?;
        let new = git::oid_from_hex(std::str::from_utf8(meta[3])?)?;
        let Some(rel) = strip_prefix(&String::from_utf8_lossy(path), prefixes) else { continue };
        let Some(c) = cur else { continue };
        let list = map.entry(c).or_default();
        // a type change (file <-> symlink/submodule) keeps only the regular-file side; with line
        // rules 2 symbolic links are files and submodules count as one line, as in git
        let file = |m: &[u8], o: Oid| o != ZERO && is_regular(m);
        let sub = |m: &[u8], o: Oid| rules >= 2 && o != ZERO && (m == b"160000" || m == b"120000");
        let kind_of = |m: &[u8]| Some(if m == b"120000" { "Link" } else { "Submodule" });
        let (o_reg, n_reg) = (file(om, old), file(nm, new));
        let (o_sub, n_sub) = (sub(om, old), sub(nm, new));
        let st = match (o_reg || o_sub, n_reg || n_sub) {
            (true, true) if o_sub == n_sub && (!o_sub || om == nm) => Some(St::Modified),
            (true, true) => {
                // file <-> submodule: one goes, the other comes
                list.push(Change { st: St::Removed, fixed: if o_sub { kind_of(om) } else { None }, old, new: ZERO, rel: rel.clone() });
                Some(St::Added)
            }
            (false, true) => Some(St::Added),
            (true, false) => Some(St::Removed),
            (false, false) => None,
        };
        match st {
            Some(St::Modified) => list.push(Change { st: St::Modified, fixed: if n_sub { kind_of(nm) } else { None }, old, new, rel }),
            Some(St::Added) => list.push(Change { st: St::Added, fixed: if n_sub { kind_of(nm) } else { None }, old: ZERO, new, rel }),
            Some(St::Removed) => list.push(Change { st: St::Removed, fixed: if o_sub { kind_of(om) } else { None }, old, new: ZERO, rel }),
            None => {}
        }
    }
    Ok(map)
}

/// What a commit does to its files: blobs needed to diff them (files and symlinks, not
/// submodules) and the status (A, D or M) per path.
#[derive(Default)]
pub struct CommitChanges {
    pub blobs: Vec<Oid>,
    pub status: HashMap<String, char>,
}

/// From `diff-tree --stdin -z --raw` output.
pub fn commit_changes(out: &[u8]) -> Result<HashMap<Oid, CommitChanges>> {
    let mut map: HashMap<Oid, CommitChanges> = HashMap::new();
    let mut cur: Option<Oid> = None;
    let mut it = out.split(|&b| b == 0);
    while let Some(tok) = it.next() {
        let tok = tok.strip_prefix(b"\n").unwrap_or(tok);
        if tok.is_empty() {
            continue;
        }
        if tok[0] != b':' {
            cur = Some(git::oid_from_hex(std::str::from_utf8(tok)?)?);
            continue;
        }
        let path = it.next().ok_or_else(|| anyhow!("raw entry without path"))?;
        let meta: Vec<&[u8]> = tok[1..].split(|&b| b == b' ').collect();
        let (Some(c), true) = (cur, meta.len() >= 5) else { continue };
        let e = map.entry(c).or_default();
        for (mode, sha) in [(meta[0], meta[2]), (meta[1], meta[3])] {
            let oid = git::oid_from_hex(std::str::from_utf8(sha)?)?;
            if oid != ZERO && mode != b"160000" {
                e.blobs.push(oid);
            }
        }
        let st = match meta[4].first() {
            Some(b'A') => 'A',
            Some(b'D') => 'D',
            _ => 'M', // also type changes
        };
        e.status.insert(String::from_utf8_lossy(path).into_owned(), st);
    }
    Ok(map)
}

/// (component, kind, language) of a path, as in the LOC statistics.
pub fn bucket_of(path: &str, comp_segs: &[String], markdown_docs: bool, rules: i32) -> ChurnKey {
    let (comp, kind) = classify_path(path, comp_segs);
    // the content of an include file is not known here
    let lang = match lang_of(path, rules) {
        Some(k) if rules >= 2 => crate::lines::key_language(&k),
        Some(k) if k == classify::INC => "Include file".to_string(),
        Some(k) => k,
        None => UNKNOWN_LANG.to_string(),
    };
    let kind = classify::report_kind(kind, &lang, markdown_docs).to_string();
    (comp, kind, lang)
}

fn strip_prefix(path: &str, prefixes: &[String]) -> Option<String> {
    for p in prefixes {
        if p.is_empty() {
            return Some(path.to_string());
        }
        if let Some(rest) = path.strip_prefix(p.as_str()).and_then(|r| r.strip_prefix('/')) {
            return Some(rest.to_string());
        }
    }
    None
}

/// Key of a path under the line rules (see classify::blob_key).
fn lang_of(rel: &str, rules: i32) -> Option<String> {
    classify::blob_key(rules, rel.rsplit('/').next().unwrap_or(rel))
}

/// Compute churn for many pairs sharing one mirror. Returns per pair id the stats map.
pub fn compute(
    repo: &Scratch,
    pairs: &[Pair],
    opts: &ChurnOpts,
    memo: &mut dyn FullMemo,
    progress: &mut dyn FnMut(String),
) -> Result<Vec<(i64, HashMap<ChurnKey, Churn>, Vec<FileChurn>)>> {
    // 1. changed paths, one diff-tree process per group of unique `new` shas
    let mut changes: HashMap<i64, Vec<Change>> = HashMap::new();
    let mut i = 0;
    while i < pairs.len() {
        let mut seen = HashSet::new();
        let mut group = Vec::new();
        while i < pairs.len() && seen.insert(pairs[i].new) {
            group.push(&pairs[i]);
            i += 1;
        }
        let input: Vec<(Oid, Option<Oid>)> = group.iter().map(|p| (p.new, p.base)).collect();
        let mut parsed = parse_raw(&repo.diff_tree(&input)?, &opts.path_prefixes, opts.rules)?;
        for p in group {
            changes.insert(p.id, parsed.remove(&p.new).unwrap_or_default());
        }
    }

    // 2. moves: same blob AND same language removed at one path, added at another.
    //    (an empty .php "moving" to empty.png is not a move; a .php -> .stub rename
    //    changes how the content is counted, so it stays a removal + an addition)
    let rules = opts.rules;
    let lang_name = |rel: &str| lang_of(rel, rules).unwrap_or_else(|| UNKNOWN_LANG.to_string());
    let mut moved: HashMap<i64, Vec<(String, String, Oid)>> = HashMap::new(); // (old rel, new rel, blob)
    for (id, list) in changes.iter_mut() {
        let mut removed: HashMap<(Oid, String), Vec<usize>> = HashMap::new();
        for (i, c) in list.iter().enumerate().filter(|(_, c)| c.st == St::Removed && c.fixed.is_none()) {
            removed.entry((c.old, lang_name(&c.rel))).or_default().push(i);
        }
        let mut gone: HashSet<usize> = HashSet::new();
        for (i, c) in list.iter().enumerate().filter(|(_, c)| c.st == St::Added && c.fixed.is_none()) {
            if let Some(r) = removed.get_mut(&(c.new, lang_name(&c.rel))).and_then(|v| v.pop()) {
                moved.entry(*id).or_default().push((list[r].rel.clone(), c.rel.clone(), c.new));
                gone.insert(i);
                gone.insert(r);
            }
        }
        let mut i = 0;
        list.retain(|_| {
            i += 1;
            !gone.contains(&(i - 1))
        });
    }

    // 3. what the memos must provide
    let mut stat_keys: HashSet<(Oid, String)> = HashSet::new();
    let mut diff_keys: HashSet<(Oid, Oid)> = HashSet::new();
    let mut code_keys: HashSet<CodeKey> = HashSet::new();
    for c in changes.values().flatten().filter(|c| c.fixed.is_none()) {
        let Some(l) = lang_of(&c.rel, rules) else { continue };
        if c.old != ZERO {
            stat_keys.insert((c.old, l.clone()));
        }
        if c.new != ZERO {
            stat_keys.insert((c.new, l.clone()));
        }
        if c.st == St::Modified {
            diff_keys.insert((c.old, c.new));
            code_keys.insert((c.old, c.new, l.clone()));
        }
    }
    for (_, new_rel, o) in moved.values().flatten() {
        if let Some(l) = lang_of(new_rel, rules) {
            stat_keys.insert((*o, l));
        }
    }
    let stat_keys: Vec<_> = stat_keys.into_iter().collect();
    let diff_keys: Vec<_> = diff_keys.into_iter().collect();
    let code_keys: Vec<_> = code_keys.into_iter().collect();
    let mut stats: BlobCounts<Oid> = HashMap::new();
    for chunk in stat_keys.chunks(5000) {
        stats.extend(memo.known_blobs(&classify::stored_keys(rules, chunk))?);
    }
    let mut diffs: HashMap<(Oid, Oid), (i64, i64)> = HashMap::new();
    for chunk in diff_keys.chunks(5000) {
        diffs.extend(memo.known_diffs(chunk)?);
    }
    let mut code_diffs: HashMap<CodeKey, (i64, i64)> = HashMap::new();
    for chunk in code_keys.chunks(5000) {
        code_diffs.extend(memo.known_code_diffs(chunk)?);
    }

    // 4. fetch only what is missing; work items keep both sides of a diff in one round
    let missing_stats: Vec<(Oid, String)> = stat_keys.iter().filter(|k| classify::find(&stats, &k.0, &k.1).is_none()).cloned().collect();
    // a pair is fetched when its line diff or any of its code diffs is missing
    let mut code_langs: HashMap<(Oid, Oid), Vec<String>> = HashMap::new();
    for k in code_keys.iter().filter(|k| !code_diffs.contains_key(*k)) {
        code_langs.entry((k.0, k.1)).or_default().push(k.2.clone());
    }
    let missing_diffs: Vec<(Oid, Oid)> =
        diff_keys.iter().filter(|k| !diffs.contains_key(*k) || code_langs.contains_key(*k)).cloned().collect();
    let mut stat_langs: HashMap<Oid, Vec<String>> = HashMap::new();
    for (o, l) in &missing_stats {
        stat_langs.entry(*o).or_default().push(l.clone());
    }
    let mut items: Vec<Vec<Oid>> = missing_diffs.iter().map(|(a, b)| vec![*a, *b]).collect();
    let in_diffs: HashSet<Oid> = missing_diffs.iter().flat_map(|(a, b)| [*a, *b]).collect();
    items.extend(stat_langs.keys().filter(|o| !in_diffs.contains(*o)).map(|o| vec![*o]));
    let total_items = items.len();
    if total_items > 0 {
        progress(format!(
            "churn: {} diffs + {} blob counts to compute",
            missing_diffs.len(),
            missing_stats.len()
        ));
    }
    let per_round = (opts.fetch_batch / 2).clamp(1, MAX_ROUND);
    for (round, chunk) in items.chunks(per_round).enumerate() {
        let oids: Vec<Oid> = chunk.iter().flatten().copied().collect::<HashSet<_>>().into_iter().collect();
        let _temp = repo.temp_packs()?;
        let mut cat = repo.cat_file()?; // dropped before _temp, which then frees the space
        // objects may already be local (e.g. fetched for an earlier round of this job)
        let absent: Vec<Oid> = {
            let mut v = Vec::new();
            for o in &oids {
                if cat.get(o)?.is_none() {
                    v.push(*o);
                }
            }
            v
        };
        repo.fetch_blobs(&absent)?;
        let mut data: HashMap<Oid, Vec<u8>> = HashMap::with_capacity(oids.len());
        for o in &oids {
            let obj = cat.get(o)?.ok_or_else(|| anyhow!("blob {} not delivered", git::hex(o)))?;
            data.insert(*o, obj.data);
        }
        let max = opts.max_blob_bytes;
        // git diffs files of any size; rules 2 follow it up to a size that still fits in memory
        let diff_max = if rules >= 2 { max.max(64 << 20) } else { max };
        let rows: Vec<BlobRow> = stat_langs
            .par_iter()
            .filter(|(o, _)| data.contains_key(*o))
            .flat_map_iter(|(o, langs)| {
                let d = &data[o];
                langs.iter().map(move |l| {
                    let (lang, detected, counts) = classify::count_blob(rules, l, d, max);
                    BlobRow { oid: *o, lang, detected, counts, bytes: d.len() as i64 }
                })
            })
            .collect();
        let computed: Vec<(Option<((Oid, Oid), (i64, i64))>, Vec<(CodeKey, (i64, i64))>)> = chunk
            .par_iter()
            .filter(|it| it.len() == 2)
            .map(|it| {
                let k = (it[0], it[1]);
                let (a, b) = (&data[&it[0]], &data[&it[1]]);
                let big = a.len() > diff_max || b.len() > diff_max;
                let line = (!diffs.contains_key(&k)).then(|| (k, if big { (0, 0) } else { line_diff(a, b) }));
                let code = code_langs
                    .get(&k)
                    .into_iter()
                    .flatten()
                    .map(|l| {
                        // rules 1 keep no line classes: reconcile then takes the counts' difference
                        let d = if big || rules < 2 {
                            (0, 0)
                        } else {
                            code_diff(a, b, &crate::lines::key_classes(l, a), &crate::lines::key_classes(l, b))
                        };
                        ((it[0], it[1], l.clone()), d)
                    })
                    .collect();
                (line, code)
            })
            .collect();
        let mut new_diffs = Vec::new();
        let mut new_code = Vec::new();
        for (line, code) in computed {
            new_diffs.extend(line);
            new_code.extend(code);
        }
        memo.put_blobs(&rows)?;
        memo.put_diffs(&new_diffs)?;
        memo.put_code_diffs(&new_code)?;
        code_diffs.extend(new_code);
        for r in rows {
            stat_langs.remove(&r.oid);
            stats.insert((r.oid, r.lang), (r.detected, r.counts));
        }
        diffs.extend(new_diffs);
        if total_items > per_round {
            progress(format!("churn: computed {}/{}", ((round + 1) * per_round).min(total_items), total_items));
        }
    }

    // 5. aggregate
    let comp_segs: Vec<String> =
        opts.component_root.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect();
    let mut out = Vec::with_capacity(pairs.len());
    for p in pairs {
        let mut agg: HashMap<ChurnKey, Churn> = HashMap::new();
        let mut files: Vec<FileChurn> = Vec::new();
        for c in changes.get(&p.id).into_iter().flatten() {
            let (comp, kind) = classify_path(&c.rel, &comp_segs);
            let lang = if c.fixed.is_some() { None } else { lang_of(&c.rel, rules) };
            let l = match &lang {
                // named after the newer content
                Some(k) => [&c.new, &c.old].into_iter().find_map(|o| classify::find(&stats, o, k)).map_or_else(|| k.clone(), |x| x.0),
                None if c.fixed.is_some() => c.fixed.unwrap_or_default().to_string(),
                None => UNKNOWN_LANG.to_string(),
            };
            let kind = classify::report_kind(kind, &l, opts.markdown_docs);
            let get = |o: &Oid| -> Result<Counts> {
                match &lang {
                    Some(l) => classify::find(&stats, o, l).map(|x| x.1).ok_or_else(|| anyhow!("blob {} not counted", git::hex(o))),
                    None if c.fixed.is_some() => Ok(Counts { files: 1, text: 1, ..Default::default() }),
                    None => Ok(Counts::default()),
                }
            };
            let mut ch = Churn::default();
            match c.st {
                St::Added => {
                    let n = get(&c.new)?;
                    ch.files_added = 1;
                    ch.lines_added = n.code + n.comment + n.blank + n.text;
                    ch.code_added = n.code;
                    (ch.net_code, ch.net_comment, ch.net_blank, ch.net_text) = (n.code, n.comment, n.blank, n.text);
                }
                St::Removed => {
                    let o = get(&c.old)?;
                    ch.files_removed = 1;
                    ch.lines_removed = o.code + o.comment + o.blank + o.text;
                    ch.code_removed = o.code;
                    (ch.net_code, ch.net_comment, ch.net_blank, ch.net_text) = (-o.code, -o.comment, -o.blank, -o.text);
                }
                St::Modified => {
                    ch.files_modified = 1;
                    if c.fixed.is_some() {
                        (ch.lines_added, ch.lines_removed) = (1, 1);
                    } else if lang.is_some() {
                        let (o, n) = (get(&c.old)?, get(&c.new)?);
                        let (a, r) = *diffs.get(&(c.old, c.new)).ok_or_else(|| anyhow!("diff missing"))?;
                        (ch.lines_added, ch.lines_removed) = (a, r);
                        let cd = *code_diffs
                            .get(&(c.old, c.new, lang.clone().unwrap_or_default()))
                            .ok_or_else(|| anyhow!("code diff missing"))?;
                        (ch.code_added, ch.code_removed) = reconcile(cd, o.code, n.code);
                        (ch.net_code, ch.net_comment, ch.net_blank, ch.net_text) = (n.code - o.code, n.comment - o.comment, n.blank - o.blank, n.text - o.text);
                    }
                }
            }
            files.push(FileChurn {
                path: c.rel.clone(),
                component: comp.clone(),
                kind: kind.to_string(),
                language: l.clone(),
                status: match c.st { St::Added => 'A', St::Removed => 'D', St::Modified => 'M' },
                added: ch.lines_added,
                removed: ch.lines_removed,
            });
            agg.entry((comp, kind.to_string(), l)).or_default().add(&ch);
        }
        // a move changes no lines, but its content leaves the old bucket and joins the new one
        for (old_rel, new_rel, o) in moved.get(&p.id).into_iter().flatten() {
            let (l, n) = match lang_of(new_rel, rules) {
                Some(ln) => classify::find(&stats, o, &ln).ok_or_else(|| anyhow!("moved blob {} not counted", git::hex(o)))?,
                None => (UNKNOWN_LANG.to_string(), Counts::default()),
            };
            let (oc, ok) = classify_path(old_rel, &comp_segs);
            let ok = classify::report_kind(ok, &l, opts.markdown_docs);
            let from = agg.entry((oc, ok.to_string(), l.clone())).or_default();
            (from.net_code, from.net_comment, from.net_blank, from.net_text) = (from.net_code - n.code, from.net_comment - n.comment, from.net_blank - n.blank, from.net_text - n.text);
            let (nc, nk) = classify_path(new_rel, &comp_segs);
            let nk = classify::report_kind(nk, &l, opts.markdown_docs);
            files.push(FileChurn {
                path: new_rel.clone(),
                component: nc.clone(),
                kind: nk.to_string(),
                language: l.clone(),
                status: 'R',
                added: 0,
                removed: 0,
            });
            let to = agg.entry((nc, nk.to_string(), l)).or_default();
            to.files_moved += 1;
            (to.net_code, to.net_comment, to.net_blank, to.net_text) = (to.net_code + n.code, to.net_comment + n.comment, to.net_blank + n.blank, to.net_text + n.text);
        }
        out.push((p.id, agg, files));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_counts_like_git() {
        let a = b"a\nb\nc\nd\n";
        let b = b"a\nB\nc\nd\ne\n";
        assert_eq!(line_diff(a, b), (2, 1));
        assert_eq!(line_diff(b"", b"x\ny\n"), (2, 0));
    }

    #[test]
    fn code_diff_counts_code_only() {
        use crate::lines::key_classes;
        let old = b"// note\nint a;\n\nint b;\n";
        let new = b"// note\n// more\nint a;\n\nint c;\nint d;\n";
        let (oc, nc) = (key_classes("c", old), key_classes("c", new));
        // added: "int c;", "int d;" (the comment and nothing else); removed: "int b;"
        assert_eq!(code_diff(old, new, &oc, &nc), (2, 1));
        // a kept line turned into a comment is removed code
        let new2 = b"/*\nint a;\n*/\n";
        let old2 = b"int a;\n";
        let d = code_diff(old2, new2, &key_classes("c", old2), &key_classes("c", new2));
        assert_eq!(d, (0, 1));
        assert_eq!(reconcile((0, 0), 10, 7), (0, 3));
        assert_eq!(reconcile((2, 1), 10, 12), (3, 1));
        assert_eq!(reconcile((2, 1), 10, 11), (2, 1));
    }

    #[test]
    fn classification_matches_scan_buckets() {
        let root: Vec<String> = vec!["src".into(), "Illuminate".into()];
        assert_eq!(classify_path("src/Illuminate/Http/Request.php", &root), ("Http".into(), "src"));
        assert_eq!(classify_path("src/Illuminate/helpers.php", &root), ("(root)".into(), "src"));
        assert_eq!(classify_path("tests/Http/RequestTest.php", &root), ("(tests)".into(), "tests"));
        assert_eq!(classify_path("composer.json", &root), ("(top-level files)".into(), "src"));
        assert_eq!(classify_path("src/other.php", &root), ("(src files)".into(), "src"));
        assert_eq!(classify_path("vendor/x/tests/a.php", &[]), ("vendor".into(), "vendor"));
    }

    #[test]
    fn parses_raw_output_with_prefix() {
        let z = "0000000000000000000000000000000000000000";
        let a = "1111111111111111111111111111111111111111";
        let b = "2222222222222222222222222222222222222222";
        let raw = format!(
            "{a}\0:100644 100644 {a} {b} M\0laravel/x.php\0:000000 100644 {z} {b} A\0README\0\n:160000 160000 {a} {b} M\0laravel/sub\0"
        );
        let cc = &commit_changes(raw.as_bytes()).unwrap()[&git::oid_from_hex(a).unwrap()];
        assert_eq!(cc.blobs.len(), 3); // M: 2, A: 1, submodule: 0
        assert_eq!((cc.status["laravel/x.php"], cc.status["README"]), ('M', 'A'));
        let m = parse_raw(raw.as_bytes(), &["laravel".into()], 1).unwrap();
        let list = &m[&git::oid_from_hex(a).unwrap()];
        assert_eq!(list.len(), 1); // README outside prefix, submodule not a regular file
        assert_eq!(list[0].rel, "x.php");
        assert_eq!(list[0].st, St::Modified);
    }
}
