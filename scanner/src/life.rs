//! Life of every line on the main branch: which commit wrote it, and when it disappeared.
//!
//! All commits are replayed from the first to the last. For every file the state holds, line by
//! line, the commit that wrote it (what `git blame` answers), kept for each branch of history that
//! is still needed. Comparing the main line before and after each of its commits gives births and
//! deaths. Renames, also with changes, keep the origin of their lines; lines moved between files
//! do not, so a move is a death and a birth.
//!
//! 1. `compute_edits`: per commit the changed line ranges, from blobs fetched for the purpose
//! 2. `replay`: pure computation on those, no content needed

use crate::churn;
use crate::git::{self, CatFile, Oid, Scratch};
use anyhow::{anyhow, bail, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Bump when edits or the rules for what counts change.
pub const VER: i32 = 1;

/// (first line replaced, 0-based; lines removed; lines inserted)
pub type Hunk = (u32, u32, u32);

/// One changed file. hunks None = not text (any more), it has no lines from here on.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FileEdit {
    #[serde(rename = "o", skip_serializing_if = "Option::is_none", default)]
    pub old: Option<String>,
    #[serde(rename = "n", skip_serializing_if = "Option::is_none", default)]
    pub new: Option<String>,
    #[serde(rename = "h", skip_serializing_if = "Option::is_none", default)]
    pub hunks: Option<Vec<Hunk>>,
}

#[derive(Clone, Debug)]
pub struct Commit {
    pub sha: Oid,
    pub time: i64,
    /// positions in the list of commits, which is in topological order, oldest first
    pub parents: Vec<usize>,
}

/// Like `is_code`, with directories that are the project's own although a rule calls them vendor:
/// Chromium keeps its engine in third_party/blink.
pub struct Scope {
    pub own: Vec<String>,
}

impl Scope {
    pub fn counts(&self, path: &str) -> bool {
        is_code(self.own.iter().find_map(|d| path.strip_prefix(d.as_str())?.strip_prefix('/')).unwrap_or(path))
    }
}

/// Is this a line people write as code? Data and documentation are not.
pub fn is_code(path: &str) -> bool {
    let (_, kind, lang) = churn::bucket_of(path, &[], true, 1);
    matches!(kind.as_str(), "src" | "tests")
        && !matches!(
            lang.as_str(),
            crate::classify::UNKNOWN_LANG | "JSON" | "YAML" | "TOML" | "XML" | "SVG" | "Plain Text" | "Text" | "Markdown" | "MDX" | "INI"
        )
}

// ---------------------------------------------------------------- edits

#[derive(Clone)]
struct Raw {
    old: Option<(String, Oid)>,
    new: Option<(String, Oid)>,
}

const ZERO: Oid = [0; 20];

/// `diff-tree --stdin -z --raw`, with or without renames; regular files only.
fn parse_raw(out: &[u8]) -> Result<HashMap<Oid, Vec<Raw>>> {
    let mut map: HashMap<Oid, Vec<Raw>> = HashMap::new();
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
        let meta: Vec<&[u8]> = tok[1..].split(|&b| b == b' ').collect();
        let mut path = || -> Result<String> {
            Ok(String::from_utf8_lossy(it.next().ok_or_else(|| anyhow!("raw entry without path"))?).into_owned())
        };
        let first = path()?;
        let second = if matches!(meta.get(4).and_then(|s| s.first()), Some(b'R' | b'C')) { path()? } else { first.clone() };
        let (Some(c), true) = (cur, meta.len() >= 5) else { bail!("unexpected raw entry") };
        let side = |mode: &[u8], sha: &[u8], path: String| -> Result<Option<(String, Oid)>> {
            let oid = git::oid_from_hex(std::str::from_utf8(sha)?)?;
            Ok((churn::is_regular(mode) && oid != ZERO).then_some((path, oid)))
        };
        let r = Raw { old: side(meta[0], meta[2], first)?, new: side(meta[1], meta[3], second)? };
        if r.old.is_some() || r.new.is_some() {
            map.entry(c).or_default().push(r);
        }
    }
    Ok(map)
}

/// git's own rule: a NUL byte near the start means binary.
fn is_text(d: &[u8], max: usize) -> bool {
    d.len() <= max && !d[..d.len().min(8000)].contains(&0)
}

pub fn hunks(old: &[u8], new: &[u8]) -> Vec<Hunk> {
    use imara_diff::{sources::byte_lines, Algorithm, Diff, InternedInput};
    let input = InternedInput::new(byte_lines(old), byte_lines(new));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    // where a changed block can slide up or down, choose its place as git does
    diff.postprocess_lines(&input);
    diff.hunks()
        .map(|h| (h.before.start, h.before.end - h.before.start, h.after.end - h.after.start))
        .collect()
}

pub struct EditOpts<'a> {
    /// blobs are not in the repository: fetch them per round and drop them again
    pub fetch: bool,
    pub max_blob: usize,
    /// Large repositories: only files this says yes to get line ranges, the others have no lines
    /// as far as the replay is concerned. Spares most of the download.
    pub only: Option<&'a (dyn Fn(&str) -> bool + Sync)>,
}

/// Changes of one commit in a large repository, with moved files put together by us: git's own
/// search reads every added and deleted file, and one commit with 14,000 new files took it minutes
/// and gigabytes.
struct Lean {
    /// settled without content: changed in place, same content elsewhere, only added or deleted
    raws: Vec<Raw>,
    /// deleted and added files that count and may be the two ends of a move with changes
    gone: Vec<(String, Oid)>,
    come: Vec<(String, Oid)>,
}

const EMPTY_BLOB: &str = "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391";
/// Beyond so many comparisons only files with the same name are compared.
const MAX_PAIRS: usize = 40_000;

fn base_name(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

impl Lean {
    fn new(raws: &[Raw], only: &dyn Fn(&str) -> bool) -> Lean {
        let mut l = Lean { raws: Vec::new(), gone: Vec::new(), come: Vec::new() };
        let (mut gone, mut come) = (Vec::new(), Vec::new());
        for r in raws {
            match (&r.old, &r.new) {
                (Some(o), None) => gone.push(o.clone()),
                (None, Some(n)) => come.push(n.clone()),
                _ => l.raws.push(r.clone()),
            }
        }
        // the same content: for each new file an old one with its name if there is one
        let mut by_id: HashMap<Oid, Vec<String>> = HashMap::new();
        for (p, o) in gone.iter().rev().filter(|x| git::hex(&x.1) != EMPTY_BLOB) {
            by_id.entry(*o).or_default().push(p.clone());
        }
        let mut taken: HashSet<String> = HashSet::new();
        for (path, oid) in come {
            let from = by_id.get_mut(&oid).filter(|v| !v.is_empty()).map(|v| {
                let i = v.iter().rposition(|o| base_name(o) == base_name(&path)).unwrap_or(v.len() - 1);
                v.remove(i)
            });
            match from {
                Some(old) => {
                    taken.insert(old.clone());
                    l.raws.push(Raw { old: Some((old, oid)), new: Some((path, oid)) });
                }
                None if only(&path) => l.come.push((path, oid)),
                None => l.raws.push(Raw { old: None, new: Some((path, oid)) }),
            }
        }
        for (path, oid) in gone.into_iter().filter(|g| !taken.contains(&g.0)) {
            if only(&path) {
                l.gone.push((path, oid));
            } else {
                l.raws.push(Raw { old: Some((path, oid)), new: None });
            }
        }
        // what cannot be the end of a move needs no content to decide that
        if l.gone.len() * l.come.len() > MAX_PAIRS {
            let names: HashSet<String> = l.come.iter().map(|x| base_name(&x.0).to_string()).collect();
            let (maybe, not): (Vec<_>, Vec<_>) = std::mem::take(&mut l.gone).into_iter().partition(|g| names.contains(base_name(&g.0)));
            l.gone = maybe;
            l.raws.extend(not.into_iter().map(|g| Raw { old: Some(g), new: None }));
        } else if l.come.is_empty() {
            l.raws.extend(std::mem::take(&mut l.gone).into_iter().map(|g| Raw { old: Some(g), new: None }));
        }
        l
    }

    fn blobs(&self, only: &dyn Fn(&str) -> bool) -> Vec<Oid> {
        let mut v = needed_blobs(self.raws.iter(), only);
        v.extend(self.gone.iter().chain(&self.come).map(|x| x.1));
        v
    }

    /// Pair deleted and added files that share at least half of their content, best first, as git
    /// does. `get` = content of a blob.
    fn pair(mut self, get: &mut dyn FnMut(&Oid) -> Result<Vec<u8>>) -> Result<Vec<Raw>> {
        if !self.gone.is_empty() && !self.come.is_empty() {
            let mut read = |v: &[(String, Oid)]| v.iter().map(|x| get(&x.1)).collect::<Result<Vec<_>>>();
            let (a, b) = (read(&self.gone)?, read(&self.come)?);
            let (a, b): (Vec<Lines64>, Vec<Lines64>) = (a.par_iter().map(|d| Lines64::new(d)).collect(), b.par_iter().map(|d| Lines64::new(d)).collect());
            let all = a.len() * b.len() <= MAX_PAIRS;
            let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
            for (i, g) in self.gone.iter().enumerate() {
                by_name.entry(base_name(&g.0)).or_default().push(i);
            }
            let mut found: Vec<(u32, bool, usize, usize)> = (0..b.len())
                .into_par_iter()
                .flat_map_iter(|j| {
                    let name = base_name(&self.come[j].0);
                    let candidates: Vec<usize> = if all { (0..a.len()).collect() } else { by_name.get(name).into_iter().flatten().take(200).copied().collect() };
                    let (a, b, gone) = (&a, &b, &self.gone);
                    candidates.into_iter().filter_map(move |i| {
                        let score = a[i].shared(&b[j]);
                        (score >= 500).then(|| (score, base_name(&gone[i].0) == name, i, j))
                    })
                })
                .collect();
            found.sort_by(|x, y| (y.0, y.1, x.2, x.3).cmp(&(x.0, x.1, y.2, y.3)));
            let (mut used_a, mut used_b) = (HashSet::new(), HashSet::new());
            for (_, _, i, j) in found {
                if !used_a.contains(&i) && !used_b.contains(&j) {
                    used_a.insert(i);
                    used_b.insert(j);
                    self.raws.push(Raw { old: Some(self.gone[i].clone()), new: Some(self.come[j].clone()) });
                }
            }
            let rest = |v: &mut Vec<(String, Oid)>, used: &HashSet<usize>| {
                let mut k = 0;
                v.retain(|_| (!used.contains(&k), k += 1).0);
            };
            rest(&mut self.gone, &used_a);
            rest(&mut self.come, &used_b);
        }
        self.raws.extend(self.gone.into_iter().map(|g| Raw { old: Some(g), new: None }));
        self.raws.extend(self.come.into_iter().map(|c| Raw { old: None, new: Some(c) }));
        Ok(self.raws)
    }
}

/// The lines of a file by hash, with the bytes they take.
struct Lines64 {
    size: usize,
    lines: HashMap<u64, u32>,
}

impl Lines64 {
    fn new(d: &[u8]) -> Lines64 {
        use std::hash::{BuildHasher, BuildHasherDefault};
        let h = BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default();
        let mut lines: HashMap<u64, u32> = HashMap::new();
        if d.len() <= 2 << 20 {
            for l in d.split_inclusive(|&b| b == b'\n') {
                *lines.entry(h.hash_one(l)).or_default() += l.len() as u32;
            }
        }
        Lines64 { size: d.len(), lines }
    }

    /// content in both, per mille of the larger one
    fn shared(&self, o: &Lines64) -> u32 {
        let (small, large) = (self.size.min(o.size), self.size.max(o.size));
        if large == 0 || small * 2 < large {
            return 0;
        }
        let (x, y) = if self.lines.len() < o.lines.len() { (self, o) } else { (o, self) };
        let both: u64 = x.lines.iter().filter_map(|(h, n)| y.lines.get(h).map(|m| *n.min(m) as u64)).sum();
        (both * 1000 / large as u64) as u32
    }
}

/// Blobs `edits_of` reads for these changes.
fn needed_blobs<'a>(raws: impl Iterator<Item = &'a Raw>, only: &dyn Fn(&str) -> bool) -> Vec<Oid> {
    let mut v = Vec::new();
    for r in raws {
        let Some(n) = r.new.as_ref().filter(|n| only(&n.0)) else { continue };
        match r.old.as_ref().filter(|o| only(&o.0)) {
            Some(o) if o.1 == n.1 => {}
            Some(o) => v.extend([o.1, n.1]),
            None => v.push(n.1),
        }
    }
    v
}

/// Edits of `todo` (all parents), for whoever stores them: (commit, parent number, edits).
pub fn compute_edits(
    repo: &Scratch,
    commits: &[Commit],
    todo: &[usize],
    opts: &EditOpts,
    before_round: &mut dyn FnMut(usize) -> Result<()>,
    done: &mut dyn FnMut(Vec<(Oid, i16, Vec<FileEdit>)>) -> Result<()>,
) -> Result<()> {
    let (per_group, round_blobs) = if opts.only.is_some() { (1200, 24_000) } else { (300, 5000) };
    for group in todo.chunks(per_group) {
        // what changed, without content; k = parent number
        let mut plain: Vec<HashMap<Oid, Vec<Raw>>> = Vec::new();
        for k in 0.. {
            let pairs: Vec<(Oid, Option<Oid>)> = group
                .iter()
                .filter(|&&i| k == 0 || commits[i].parents.len() > k)
                .map(|&i| (commits[i].sha, commits[i].parents.get(k).map(|&p| commits[p].sha)))
                .collect();
            if pairs.is_empty() {
                break;
            }
            plain.push(parse_raw(&repo.diff_tree(&pairs)?)?);
        }
        let touched = |i: usize| -> HashSet<&str> {
            plain[0].get(&commits[i].sha).into_iter().flatten().filter_map(|r| r.new.as_ref().map(|n| n.0.as_str())).collect()
        };
        let blobs_of = |i: usize| -> Vec<Oid> {
            let sha = &commits[i].sha;
            if let Some(only) = opts.only {
                let mut v = plain[0].get(sha).map(|r| Lean::new(r, only).blobs(only)).unwrap_or_default();
                if plain.len() > 1 && commits[i].parents.len() > 1 {
                    let t = touched(i);
                    let others = plain.iter().skip(1).flat_map(|p| p.get(sha).into_iter().flatten());
                    v.extend(needed_blobs(others.filter(|r| r.new.as_ref().is_some_and(|n| t.contains(n.0.as_str()))), only));
                }
                return v;
            }
            let mut v: Vec<Oid> =
                plain[0].get(sha).into_iter().flatten().flat_map(|r| r.old.iter().chain(&r.new).map(|x| x.1)).collect();
            let t = touched(i);
            for p in plain.iter().skip(1) {
                let rs = p.get(sha).into_iter().flatten().filter(|r| r.new.as_ref().is_some_and(|n| t.contains(n.0.as_str())));
                v.extend(rs.flat_map(|r| r.old.iter().chain(&r.new).map(|x| x.1)));
            }
            v
        };
        let mut rest = group;
        while !rest.is_empty() {
            // as many commits as fit in one round, at least one
            let (mut need, mut order, mut n) = (HashSet::new(), Vec::new(), 0);
            while n < rest.len() {
                let b = blobs_of(rest[n]);
                if n > 0 && need.len() + b.len() > round_blobs {
                    break;
                }
                order.extend(b.into_iter().filter(|o| need.insert(*o)));
                n += 1;
            }
            let round = &rest[..n];
            before_round(n)?;
            let _temp = if opts.fetch { Some(repo.temp_packs()?) } else { None };
            if opts.fetch {
                // neighbours stay together: versions of one file travel as small differences
                fetch_parallel(repo, &order, if opts.only.is_some() { 3 } else { 1 }, 5000)?;
            }
            let mut cat = repo.cat_file()?; // dropped before _temp
            let mut renamed = match opts.only {
                None => {
                    let pairs: Vec<(Oid, Option<Oid>)> =
                        round.iter().map(|&i| (commits[i].sha, commits[i].parents.first().map(|&p| commits[p].sha))).collect();
                    parse_raw(&repo.diff_tree_renames(&pairs)?)?
                }
                Some(only) => {
                    let mut m = HashMap::new();
                    for &i in round {
                        if let Some(r) = plain[0].get(&commits[i].sha) {
                            m.insert(commits[i].sha, Lean::new(r, only).pair(&mut |o| Ok(cat.must(o)?.data))?);
                        }
                    }
                    m
                }
            };
            let mut out = Vec::new();
            for &i in round {
                let c = &commits[i];
                let first = renamed.remove(&c.sha).unwrap_or_default();
                let t = touched(i);
                out.push((c.sha, 0, edits_of(&mut cat, first, opts)?));
                for (k, p) in plain.iter().enumerate().skip(1).take(c.parents.len().saturating_sub(1)) {
                    let rs = p.get(&c.sha).into_iter().flatten().filter(|r| r.new.as_ref().is_some_and(|n| t.contains(n.0.as_str())));
                    let rs = rs.map(|r| Raw { old: r.old.clone(), new: r.new.clone() }).collect();
                    out.push((c.sha, k as i16, edits_of(&mut cat, rs, opts)?));
                }
            }
            drop(cat);
            done(out)?;
            rest = &rest[n..];
        }
    }
    Ok(())
}

/// Several requests at a time: GitHub thinks longer than it sends.
fn fetch_parallel(repo: &Scratch, oids: &[Oid], streams: usize, most: usize) -> Result<()> {
    if oids.is_empty() {
        return Ok(());
    }
    let size = oids.len().div_ceil(streams).clamp(500, most);
    let parts: Vec<&[Oid]> = oids.chunks(size).collect();
    for some in parts.chunks(streams) {
        std::thread::scope(|s| {
            let running: Vec<_> = some.iter().map(|p| s.spawn(move || repo.fetch_blobs(p))).collect();
            running.into_iter().try_for_each(|t| t.join().map_err(|_| anyhow!("fetch panicked"))?)
        })?;
    }
    Ok(())
}

fn edits_of(cat: &mut CatFile, raws: Vec<Raw>, opts: &EditOpts) -> Result<Vec<FileEdit>> {
    let max_blob = opts.max_blob;
    let counts = |x: &Option<(String, Oid)>| x.as_ref().is_some_and(|x| opts.only.is_none_or(|only| only(&x.0)));
    let mut out = Vec::with_capacity(raws.len());
    for part in raws.chunks(500) {
        let mut data = Vec::with_capacity(part.len());
        for r in part {
            // a file that did not count has no lines: all of it is new once it does
            let (old_counts, new_counts) = (counts(&r.old), counts(&r.new));
            let same = old_counts && matches!((&r.old, &r.new), (Some(o), Some(n)) if o.1 == n.1);
            let mut get = |x: &Option<(String, Oid)>| -> Result<Vec<u8>> {
                match x {
                    Some((_, oid)) if !same => Ok(cat.must(oid)?.data),
                    _ => Ok(Vec::new()),
                }
            };
            // a deleted file needs no content
            data.push(if !new_counts { (Vec::new(), Vec::new()) } else { (if old_counts { get(&r.old)? } else { Vec::new() }, get(&r.new)?) });
        }
        out.par_extend(part.par_iter().zip(data).map(|(r, (o, n))| {
            // from binary to text: the old state has no lines either
            let text = is_text(&n, max_blob);
            let old: &[u8] = if is_text(&o, max_blob) { &o } else { &[] };
            FileEdit {
                old: r.old.as_ref().map(|x| x.0.clone()),
                new: r.new.as_ref().map(|x| x.0.clone()),
                hunks: (counts(&r.new) && text).then(|| hunks(old, &n)),
            }
        }));
    }
    Ok(out)
}

// ---------------------------------------------------------------- replay

pub type Lines = Arc<Vec<u32>>;
pub type State = HashMap<String, Lines>;

#[derive(Default)]
pub struct Life {
    /// commit -> lines it brought to the main line; when coarse: first day of the week they were
    /// written in (days since 1970) -> lines
    pub births: HashMap<u32, i64>,
    /// (commit or week, age in days) -> lines of it that disappeared then; when coarse, ages above
    /// 100 days are rounded down to weeks
    pub deaths: HashMap<(u32, i32), i64>,
    pub head: State,
}

/// A line of a merge whose origin is still open.
const OPEN: u32 = u32::MAX;

fn apply(old: &[u32], hunks: &[Hunk], origin: u32) -> Result<Vec<u32>> {
    let mut v = Vec::with_capacity(old.len());
    let mut pos = 0usize;
    for &(start, removed, added) in hunks {
        let (s, e) = (start as usize, start as usize + removed as usize);
        if s < pos || e > old.len() {
            bail!("edit does not fit its file");
        }
        v.extend_from_slice(&old[pos..s]);
        v.resize(v.len() + added as usize, origin);
        pos = e;
    }
    v.extend_from_slice(&old[pos..]);
    Ok(v)
}

pub fn replay<'a>(
    commits: &[Commit],
    edits: &dyn Fn(usize, usize) -> Result<std::borrow::Cow<'a, [FileEdit]>>,
    counts: &dyn Fn(&str) -> bool,
    coarse: bool,
) -> Result<Life> {
    let mut life = Life::default();
    if commits.is_empty() {
        return Ok(life);
    }
    let mut on_main = vec![false; commits.len()];
    let mut i = commits.len() - 1;
    loop {
        on_main[i] = true;
        match commits[i].parents.first() {
            Some(&p) => i = p,
            None => break,
        }
    }
    let mut needed = vec![0u32; commits.len()];
    for p in commits.iter().flat_map(|c| &c.parents) {
        needed[*p] += 1;
    }
    let mut counted: HashMap<String, bool> = HashMap::new();
    let mut is_counted = |p: &str| *counted.entry(p.to_string()).or_insert_with(|| counts(p));
    let empty: Lines = Arc::new(Vec::new());
    let mut states: HashMap<usize, State> = HashMap::new();

    for (i, c) in commits.iter().enumerate() {
        let me = i as u32;
        let merge = c.parents.len() > 1;
        let files = edits(i, 0)?;
        // the parent's state is taken over when nobody else needs it
        let mut st = match c.parents.first() {
            None => State::new(),
            Some(p) if needed[*p] == 1 => states.remove(p).ok_or_else(|| anyhow!("state of a parent is missing"))?,
            Some(p) => states.get(p).ok_or_else(|| anyhow!("state of a parent is missing"))?.clone(),
        };
        // read everything before writing: a file may move to a path another one leaves
        let mut changed: Vec<(Lines, Option<(&str, Vec<u32>)>, bool)> = Vec::with_capacity(files.len());
        for f in files.iter() {
            let old = f.old.as_ref().and_then(|p| st.get(p)).unwrap_or(&empty).clone();
            let new = match (&f.new, &f.hunks) {
                (Some(n), Some(h)) => Some((n.as_str(), apply(&old, h, if merge { OPEN } else { me })?)),
                (Some(n), None) => Some((n.as_str(), Vec::new())),
                _ => None,
            };
            let old_counts = f.old.as_deref().is_some_and(&mut is_counted);
            changed.push((old, new, old_counts));
        }
        if merge {
            // lines new to the first parent come from another one, or were written in the merge
            for k in 1..c.parents.len() {
                let other = states.get(&c.parents[k]).ok_or_else(|| anyhow!("state of a parent is missing"))?;
                let differs = edits(i, k)?;
                let by_path: HashMap<&str, &FileEdit> = differs.iter().filter_map(|f| f.new.as_deref().map(|n| (n, f))).collect();
                for (path, lines) in changed.iter_mut().filter_map(|x| x.1.as_mut()) {
                    if !lines.contains(&OPEN) {
                        continue;
                    }
                    let theirs = other.get(*path).unwrap_or(&empty);
                    let alt = match by_path.get(*path) {
                        None => theirs.to_vec(),
                        Some(FileEdit { old: Some(_), hunks: Some(h), .. }) => apply(theirs, h, OPEN)?,
                        Some(_) => continue,
                    };
                    if alt.len() == lines.len() {
                        lines.iter_mut().zip(alt).filter(|(x, _)| **x == OPEN).for_each(|(x, a)| *x = a);
                    }
                }
            }
            for x in changed.iter_mut().filter_map(|x| x.1.as_mut()).flat_map(|x| x.1.iter_mut()).filter(|x| **x == OPEN) {
                *x = me;
            }
        }
        if on_main[i] {
            let mut delta: HashMap<u32, i64> = HashMap::new();
            for (old, new, old_counts) in &changed {
                let new = new.as_ref().filter(|(path, _)| is_counted(path)).map(|(_, lines)| lines);
                // nearly always a few lines of a long file change: skip what stays at both ends
                let (a, b): (&[u32], &[u32]) = (if *old_counts { old } else { &[] }, new.map_or(&[], |l| l));
                let start = a.iter().zip(b).take_while(|(x, y)| x == y).count();
                let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
                a[start..a.len() - end].iter().for_each(|o| *delta.entry(*o).or_default() -= 1);
                b[start..b.len() - end].iter().for_each(|o| *delta.entry(*o).or_default() += 1);
            }
            let day = c.time.div_euclid(86400);
            for (o, n) in delta {
                let born = commits[o as usize].time.div_euclid(86400);
                let key = if coarse { (born.max(0) / 7 * 7) as u32 } else { o };
                if n > 0 {
                    *life.births.entry(key).or_default() += n;
                } else if n < 0 {
                    let age = (day - born).max(0) as i32;
                    let age = if coarse && age > 100 { age / 7 * 7 } else { age };
                    *life.deaths.entry((key, age)).or_default() -= n;
                }
            }
        }
        for f in files.iter() {
            if let Some(o) = &f.old {
                st.remove(o);
            }
        }
        for (path, lines) in changed.into_iter().filter_map(|x| x.1) {
            st.insert(path.to_string(), Arc::new(lines));
        }
        for p in &c.parents {
            needed[*p] -= 1;
            if needed[*p] == 0 {
                states.remove(p);
            }
        }
        states.insert(i, st);
    }
    life.head = states.remove(&(commits.len() - 1)).unwrap_or_default();
    Ok(life)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn g(dir: &Path, args: &[&str], day: i64) -> String {
        let date = format!("{} +0000", 1_700_000_000 + day * 86400);
        let o = Command::new("git").arg("-C").arg(dir)
            .args(["-c", "user.name=A", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false", "-c", "merge.conflictStyle=merge"])
            .args(args).env("GIT_AUTHOR_DATE", &date).env("GIT_COMMITTER_DATE", &date).env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output().unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    /// Everything that makes this hard, and `git blame` as the judge.
    #[test]
    fn comments_say_nothing() {
        for l in ["// Copyright 2001 Someone", " * Redistribution and use in source", "/* All rights reserved */", "# Licensed under the", "    }"] {
            assert!(!says_something(l.as_bytes()), "{l}");
        }
        for l in ["#include <stdio.h>", "*pointer = something;", "let total = 12;"] {
            assert!(says_something(l.as_bytes()), "{l}");
        }
    }

    #[test]
    fn own_directories_count() {
        let s = Scope { own: vec!["third_party/blink/renderer".into(), "third_party/WebKit/Source".into()] };
        assert!(s.counts("third_party/blink/renderer/core/dom/node.cc") && s.counts("base/files/file.cc"));
        assert!(!s.counts("third_party/blink/rendererx/a.cc") && !s.counts("third_party/zlib/a.c"));
        assert!(!s.counts("third_party/WebKit/Source/ThirdParty/a.c") && !s.counts("third_party/blink/renderer/a.json"));
        assert!(!is_code("third_party/blink/renderer/core/dom/node.cc"));
    }

    #[test]
    fn lean_download() {
        let oid = |n: u8| [n; 20];
        let f = |p: &str, n: u8| Some((p.to_string(), oid(n)));
        let raw = |old, new| Raw { old, new };
        let sorted = |mut v: Vec<Oid>| { v.sort(); v.dedup(); v.iter().map(|o| o[0]).collect::<Vec<_>>() };
        // changes of code, not of data; an added picture is nothing
        let blobs = |r: &[Raw]| sorted(Lean::new(r, &is_code).blobs(&is_code));
        assert_eq!(blobs(&[raw(f("a.rs", 1), f("a.rs", 2)), raw(f("a.json", 3), f("a.json", 4)), raw(None, f("b.png", 5)), raw(None, f("c.rs", 6))]), [1, 2, 6]);
        // only deleted: nothing. Added and deleted: candidates for a move, unless the id says it all
        assert!(blobs(&[raw(f("a.rs", 1), None)]).is_empty());
        assert_eq!(blobs(&[raw(f("a.rs", 1), None), raw(None, f("b.rs", 2)), raw(f("m.rs", 3), None), raw(None, f("n.rs", 3))]), [1, 2]);
        // a moved file needs no content, unless it starts to count with the move
        assert!(needed_blobs([raw(f("m.rs", 3), f("n.rs", 3))].iter(), &is_code).is_empty());
        assert_eq!(needed_blobs([raw(f("m.txt", 3), f("n.rs", 3))].iter(), &is_code), [oid(3)]);
    }

    #[test]
    fn moves_in_large_repositories() {
        let f = |p: &str, n: u8| Some((p.to_string(), [n; 20]));
        let raw = |old, new| Raw { old, new };
        let text = |from: u32, to: u32| (from..to).map(|i| format!("line number {i}\n")).collect::<String>().into_bytes();
        let mut get = |o: &Oid| {
            Ok(match o[0] {
                1 => text(0, 100),    // gone
                2 => text(10, 110),   // 90% of 1
                3 => text(5, 100),    // 95% of 1
                4 => text(500, 600),  // gone, nothing like it
                _ => text(900, 1000),
            })
        };
        let pairs = |raws: &[Raw], get: &mut dyn FnMut(&Oid) -> Result<Vec<u8>>| {
            let mut v: Vec<(String, String)> = Lean::new(raws, &is_code)
                .pair(get)
                .unwrap()
                .into_iter()
                .map(|r| (r.old.map_or("-".into(), |x| x.0), r.new.map_or("-".into(), |x| x.0)))
                .collect();
            v.sort();
            v.iter().map(|(a, b)| format!("{a}>{b}")).collect::<Vec<_>>().join(" ")
        };
        // the closest one wins, the others are new or gone; same content goes to the same name
        let r = [
            raw(f("a.rs", 1), None), raw(f("z.rs", 4), None), raw(None, f("x/b.rs", 2)), raw(None, f("x/c.rs", 3)),
            raw(f("p/one.rs", 7), None), raw(f("p/two.rs", 7), None), raw(None, f("q/two.rs", 7)), raw(None, f("q/one.rs", 7)),
            raw(f("k.rs", 8), f("k.rs", 9)),
        ];
        assert_eq!(pairs(&r, &mut get), "->x/b.rs a.rs>x/c.rs k.rs>k.rs p/one.rs>q/one.rs p/two.rs>q/two.rs z.rs>-");
        // too many to compare all: only old files whose name turns up again are looked at
        let mut many = vec![raw(f("a.rs", 1), None), raw(None, f("y/a.rs", 2)), raw(None, f("y/c.rs", 3))];
        many.extend((0..300).map(|i| raw(f(&format!("old{i}.rs"), 4), None)));
        many.extend((0..300).map(|i| raw(None, f(&format!("new{i}.rs"), 5))));
        let p = pairs(&many, &mut get);
        assert!(p.contains(" a.rs>y/c.rs") && p.contains("->y/a.rs") && p.contains("old7.rs>-"));
    }

    #[test]
    fn ages_of_files() {
        let day = 86_400;
        // 1 and 2 in January 1970, 3 in March
        let commits: Vec<Commit> = [0, 3, 10, 70].iter().map(|d| Commit { sha: [0; 20], time: d * day, parents: vec![] }).collect();
        let mut head = State::new();
        head.insert("a.rs".into(), Arc::new(vec![1, 1, 3, 2, 2, 2, 3, 1, 1, 1]));
        head.insert("b.md".into(), Arc::new(vec![1]));
        head.insert("empty.rs".into(), Arc::new(vec![]));
        let ages = file_ages(&head, &commits, &is_code).unwrap();
        let m = |m| chrono::NaiveDate::from_ymd_opt(1970, m, 1).unwrap();
        assert_eq!(ages, [
            FileAge { path: "a.rs".into(), month: m(1), lines: 8, block: (4, 3, 2), block_code: None, block_text: None },
            FileAge { path: "a.rs".into(), month: m(3), lines: 2, block: (3, 1, 3), block_code: None, block_text: None },
        ]);
        // knowing the content: lines 1 and 2 say more than three lines of brackets, and the
        // bracket at the end of the last run is left out
        let data = b"let first = value;\nlet second = value;\n}\n    }\n  }\n}\n\nlet third = value;\nlet fourth = value;\n}";
        let ages = ages_of("a.rs", &head["a.rs"], &commits, Some(data)).unwrap();
        assert_eq!((ages[0].block, ages[0].block_code, ages[0].lines), ((1, 2, 1), Some(2), 8));
        assert_eq!((ages[1].block, ages[1].block_code), ((3, 1, 3), Some(0)));
        assert_eq!((ages[0].block_text.as_deref(), ages[1].block_text.as_deref()), (Some("let first = value;\nlet second = value;"), None));
        let long = "é".repeat(200);
        let wide = format!("{}…", "é".repeat(160));
        assert_eq!(excerpt(&[b"\t\tif (x) {\r\n", b"\n", b"\t\t\tgo();\n", long.as_bytes()]), format!("\t\tif (x) {{\n\n\t\t\tgo();\n{wide}"));
        assert_eq!(excerpt(&[b"\t\tif (x) {\r\n", b"\n", b"\t\t\tgo();\n"]), "if (x) {\n\n\tgo();");
        assert_eq!(excerpt(&[&b"a\n"[..]; 20]).lines().count(), 8);
        let ages = ages_of("a.rs", &head["a.rs"], &commits, Some(b"other content\n")).unwrap();
        assert_eq!((ages[0].block, ages[0].block_code), ((4, 3, 2), None));
        let read = files_to_read(&ages, m(1) + chrono::Duration::days(800));
        assert_eq!(read, ["a.rs"]);
        assert!(files_to_read(&ages, m(6)).is_empty(), "nothing is a year old");
    }

    #[test]
    fn names_follow_moves() {
        let history: Vec<Vec<(&str, &str)>> = vec![
            vec![("a", "lib/a"), ("x", "y")],
            vec![("y", "x")],                         // and back: x is still x
            vec![("lib/a", "src/a"), ("b", "c")],
            vec![("p", "q"), ("q", "p")],             // swapped, both names in use
            vec![("c", "old/c"), ("stub", "kept")],   // old/c is deleted later
            vec![("stub", "final")],                  // the name was used twice, the last move counts
        ];
        let alive = ["src/a", "x", "p", "q", "kept", "final"];
        let names = current_names(
            history.len(),
            &|i| Ok(history[i].iter().map(|(o, n)| (o.to_string(), n.to_string())).collect()),
            &|p| alive.contains(&p),
        )
        .unwrap();
        let names: Vec<(&str, &str)> = names.iter().map(|(o, n)| (o.as_str(), n.as_str())).collect();
        assert_eq!(names, [("a", "src/a"), ("b", "old/c"), ("c", "old/c"), ("lib/a", "src/a"), ("stub", "final"), ("y", "x")]);
    }

    #[test]
    fn origins_match_git_blame() {
        let dir = std::env::temp_dir().join(format!("histoloc-life-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let put = |n: &str, s: &str| std::fs::write(dir.join(n), s).unwrap();
        let body = |from: u32, to: u32| (from..=to).map(|i| format!("let v{i} = {i};\n")).collect::<String>();
        let commit = |day: i64, msg: &str| { g(&dir, &["add", "-A"], day); g(&dir, &["commit", "-qm", msg], day); };
        g(&dir, &["init", "-q", "-b", "main"], 0);
        put("a.rs", &body(1, 30));
        put("b.rs", &body(100, 110));
        put("note.md", "text\n");
        commit(0, "root");
        g(&dir, &["checkout", "-qb", "topic"], 0);
        put("a.rs", &body(1, 30).replace("let v5 = 5;", "let v5 = 50;\nlet extra = 1;"));
        put("new.rs", &body(200, 205));
        commit(1, "topic 1");
        g(&dir, &["checkout", "-q", "main"], 0);
        put("a.rs", &body(1, 30).replace("let v25 = 25;\n", ""));
        commit(2, "main deletes a line");
        g(&dir, &["merge", "-q", "--no-ff", "-m", "clean merge", "topic"], 3);
        // two files swap content by rename, one of them also edited; a file turns binary and back
        g(&dir, &["mv", "b.rs", "c.rs"], 4);
        put("c.rs", &(body(100, 110) + "let last = 0;\n"));
        put("bin.rs", "x\0y\n");
        commit(4, "rename with edit");
        put("bin.rs", "fn now_text() {}\n");
        commit(5, "binary to text");
        // conflicting change, resolved with a line of its own
        g(&dir, &["checkout", "-qb", "other"], 5);
        put("c.rs", &body(100, 110).replace("= 105;", "= 1;"));
        commit(6, "other side");
        g(&dir, &["checkout", "-q", "main"], 5);
        put("c.rs", &(body(100, 110).replace("= 105;", "= 2;") + "let last = 0;\n"));
        commit(7, "main side");
        g(&dir, &["merge", "-q", "-m", "x", "other"], 8);
        put("c.rs", &(body(100, 110).replace("= 105;", "= 3; // resolved") + "let last = 0;\n"));
        commit(8, "merge with conflict");
        std::fs::remove_file(dir.join("new.rs")).unwrap();
        commit(20, "delete a file");

        let repo = Scratch::open(&dir);
        let commits = repo.all_commits("main").unwrap();
        assert!(commits.iter().filter(|c| c.parents.len() == 2).count() == 2, "test setup: merges missing");
        let mut e: HashMap<(Oid, usize), Vec<FileEdit>> = HashMap::new();
        let todo: Vec<usize> = (0..commits.len()).collect();
        let all = EditOpts { fetch: false, max_blob: 1 << 20, only: None };
        compute_edits(&repo, &commits, &todo, &all, &mut |_| Ok(()), &mut |v| {
            for (s, k, f) in v {
                // what is stored must come back the same
                let j = serde_json::to_string(&f)?;
                assert_eq!(serde_json::from_str::<Vec<FileEdit>>(&j)?, f);
                e.insert((s, k as usize), f);
            }
            Ok(())
        }).unwrap();
        let life = replay(&commits, &|i, k| Ok(std::borrow::Cow::Borrowed(&e[&(commits[i].sha, k)][..])), &is_code, false).unwrap();
        // the lean way of large repositories: the same lines of code, nothing about other files
        let mut lean: HashMap<(Oid, usize), Vec<FileEdit>> = HashMap::new();
        compute_edits(&repo, &commits, &todo, &EditOpts { fetch: false, max_blob: 1 << 20, only: Some(&is_code) }, &mut |_| Ok(()), &mut |v| {
            lean.extend(v.into_iter().map(|(s, k, f)| ((s, k as usize), f)));
            Ok(())
        }).unwrap();
        assert!(lean.values().flatten().all(|f| f.hunks.is_none() || is_code(f.new.as_ref().unwrap())));
        let same = replay(&commits, &|i, k| Ok(std::borrow::Cow::Borrowed(&lean[&(commits[i].sha, k)][..])), &is_code, false).unwrap();
        assert_eq!((&same.births, &same.deaths), (&life.births, &life.deaths));
        let coarse = replay(&commits, &|i, k| Ok(std::borrow::Cow::Borrowed(&lean[&(commits[i].sha, k)][..])), &is_code, true).unwrap();
        assert_eq!(coarse.births.values().sum::<i64>(), life.births.values().sum::<i64>());
        assert_eq!(coarse.deaths.values().sum::<i64>(), life.deaths.values().sum::<i64>());
        assert!(coarse.births.keys().all(|d| d % 7 == 0));
        let same = verify(&repo, "main", &commits, &life, 100).unwrap();
        assert_eq!(same.0, same.1, "lines as git blame");
        assert!(same.1 > 40);

        let alive: i64 = life.head.iter().filter(|(p, _)| is_code(p)).map(|(_, l)| l.len() as i64).sum();
        assert_eq!(life.births.values().sum::<i64>() - life.deaths.values().sum::<i64>(), alive);
        let root = 0u32;
        // of the root's 41 lines: v25 gone on day 2, v5 on day 3 (merged), v105 on day 7; note.md never counted
        assert_eq!(life.births[&root], 41);
        assert_eq!((life.deaths[&(root, 2)], life.deaths[&(root, 3)], life.deaths[&(root, 7)]), (1, 1, 1));
        // the topic's new file lived from day 1 to day 20
        let topic = commits.iter().position(|c| c.time == 1_700_000_000 + 86400).unwrap() as u32;
        assert_eq!(life.deaths[&(topic, 19)], 6);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Lines of one file at the head that were written in one month.
#[derive(Debug, PartialEq, Clone)]
pub struct FileAge {
    pub path: String,
    pub month: chrono::NaiveDate,
    pub lines: i32,
    /// neighbouring lines from one commit of that month: first line (from 1), length, commit.
    /// The longest run or, when the content is known, the one with the most to read
    pub block: (i32, i32, u32),
    /// lines of the block that say something; None = content not read
    pub block_code: Option<i32>,
    /// the first lines of the block, when its content was read
    pub block_text: Option<String>,
}

/// What is left at the head from which month, for the files that count.
pub fn file_ages(head: &State, commits: &[Commit], counts: &dyn Fn(&str) -> bool) -> Result<Vec<FileAge>> {
    let mut out = Vec::new();
    let mut paths: Vec<&String> = head.iter().filter(|(p, l)| !l.is_empty() && counts(p)).map(|(p, _)| p).collect();
    paths.sort();
    for path in paths {
        out.extend(ages_of(path, &head[path], commits, None)?);
    }
    Ok(out)
}

/// Brackets, blanks, "endif;" and the like are not worth pointing at, and neither are comments: the
/// oldest lines of many files are their licence.
fn says_something(line: &[u8]) -> bool {
    let text = String::from_utf8_lossy(line);
    let t = text.trim_start();
    if ["//", "/*", "* ", "*/", "<!--", "# "].iter().any(|c| t.starts_with(c)) {
        return false;
    }
    t.chars().filter(|c| c.is_alphanumeric()).count() >= 8
}

/// The first lines of a block for showing on a page: without the indentation they share, and
/// neither long nor wide.
fn excerpt(lines: &[&[u8]]) -> String {
    const LINES: usize = 8;
    const WIDTH: usize = 160;
    let text: Vec<String> =
        lines.iter().take(LINES).map(|l| String::from_utf8_lossy(l).trim_end().replace('\0', "")).collect();
    let indent = |l: &String| l.chars().take_while(|c| matches!(c, ' ' | '\t')).collect::<String>();
    let shared = text.iter().filter(|l| !l.is_empty()).map(indent).reduce(|a, b| {
        a.chars().zip(b.chars()).take_while(|(x, y)| x == y).map(|(x, _)| x).collect()
    });
    let cut = shared.map_or(0, |s| s.len()); // spaces and tabs: one byte each
    text.iter()
        .map(|l| {
            let l = l.get(cut..).unwrap_or("");
            if l.chars().count() > WIDTH { l.chars().take(WIDTH).chain(['…']).collect() } else { l.to_string() }
        })
        .collect::<Vec<String>>()
        .join("\n")
}

pub fn ages_of(path: &str, lines: &[u32], commits: &[Commit], data: Option<&[u8]>) -> Result<Vec<FileAge>> {
    use chrono::Datelike;
    let content: Option<Vec<&[u8]>> = data.map(|d| d.split_inclusive(|&b| b == b'\n').collect());
    // another content than the one the lines were counted on would point at the wrong place
    let content = content.filter(|c| c.len() == lines.len());
    let says: Option<Vec<bool>> = content.as_ref().map(|c| c.iter().map(|l| says_something(l)).collect());
    let mut months: std::collections::BTreeMap<chrono::NaiveDate, FileAge> = Default::default();
    let mut start = 0;
    for run in lines.chunk_by(|a, b| a == b) {
        let (origin, n) = (run[0], run.len());
        let month = chrono::DateTime::from_timestamp(commits[origin as usize].time, 0)
            .and_then(|d| d.date_naive().with_day(1))
            .ok_or_else(|| anyhow!("commit date out of range"))?;
        // without the brackets and blanks around it
        let (mut from, mut len, mut code) = (start, n, None);
        if let Some(s) = says.as_ref().map(|s| &s[start..start + n]) {
            code = Some(s.iter().filter(|x| **x).count() as i32);
            if let (Some(first), Some(last)) = (s.iter().position(|x| *x), s.iter().rposition(|x| *x)) {
                (from, len) = (start + first, last - first + 1);
            }
        }
        let a = months.entry(month).or_insert_with(|| FileAge { path: path.to_string(), month, lines: 0, block: (0, 0, 0), block_code: None, block_text: None });
        a.lines += n as i32;
        if (code, len as i32) > (a.block_code, a.block.1) {
            a.block = (from as i32 + 1, len as i32, origin);
            a.block_code = code;
        }
        start += n;
    }
    if let Some(c) = &content {
        for a in months.values_mut().filter(|a| a.block_code > Some(0)) {
            let from = a.block.0 as usize - 1;
            a.block_text = Some(excerpt(&c[from..from + a.block.1 as usize]));
        }
    }
    Ok(months.into_values().collect())
}

/// Files worth reading for a good block: the oldest ones, and those with the most old lines for
/// every age the website offers.
pub fn files_to_read(ages: &[FileAge], today: chrono::NaiveDate) -> Vec<String> {
    const OLDEST: usize = 300;
    const MOST: usize = 40;
    let mut pick: std::collections::BTreeSet<&str> = Default::default();
    let mut first: HashMap<&str, chrono::NaiveDate> = HashMap::new();
    for a in ages {
        let m = first.entry(&a.path).or_insert(a.month);
        *m = a.month.min(*m);
    }
    let year_ago = today - chrono::Duration::days(365);
    let mut by_age: Vec<_> = first.iter().filter(|(_, m)| **m < year_ago).map(|(p, m)| (*m, *p)).collect();
    by_age.sort();
    pick.extend(by_age.iter().take(OLDEST).map(|x| x.1));
    for years in [1, 2, 5, 10, 15, 20] {
        let cut = today - chrono::Duration::days(years * 365);
        let mut old: HashMap<&str, i32> = HashMap::new();
        for a in ages.iter().filter(|a| a.month < cut) {
            *old.entry(&a.path).or_default() += a.lines;
        }
        let mut old: Vec<_> = old.into_iter().map(|(p, n)| (-n, p)).collect();
        old.sort();
        pick.extend(old.iter().take(MOST).map(|x| x.1));
    }
    pick.into_iter().map(str::to_string).collect()
}

/// Old name -> today's name (or the last one) of every file that was moved. `renames(i)` gives the
/// renames of commit i against its first parent, `exists` tells which names are in use at the head:
/// those speak for the file that has them now. Walks backwards, so the name a file was moved to is
/// already resolved; when a name was given up several times, the last time counts.
pub fn current_names(
    commits: usize,
    renames: &dyn Fn(usize) -> Result<Vec<(String, String)>>,
    exists: &dyn Fn(&str) -> bool,
) -> Result<Vec<(String, String)>> {
    let mut now: HashMap<String, String> = HashMap::new();
    for i in (0..commits).rev() {
        // all of one commit together: two files may swap names
        let moved: Vec<(String, String)> = renames(i)?
            .into_iter()
            .filter(|(old, new)| old != new && !now.contains_key(old))
            .map(|(old, new)| {
                let last = if exists(&new) { new } else { now.get(&new).cloned().unwrap_or(new) };
                (old, last)
            })
            .collect();
        now.extend(moved);
    }
    let mut v: Vec<_> = now.into_iter().filter(|(old, last)| old != last && !exists(old)).collect();
    v.sort();
    Ok(v)
}

/// Compare with `git blame` at the head on up to `files` files: (lines that agree, lines compared).
pub fn verify(repo: &Scratch, branch: &str, commits: &[Commit], life: &Life, files: usize) -> Result<(usize, usize)> {
    let index: HashMap<Oid, u32> = commits.iter().enumerate().map(|(i, c)| (c.sha, i as u32)).collect();
    let mut paths: Vec<&String> = life.head.iter().filter(|(_, l)| !l.is_empty()).map(|(p, _)| p).collect();
    paths.sort();
    let step = (paths.len() / files.max(1)).max(1);
    let (mut same, mut total) = (0, 0);
    for p in paths.into_iter().step_by(step).take(files) {
        let blame = repo.blame(branch, p)?;
        let ours = &life.head[p];
        if blame.len() != ours.len() {
            bail!("{p}: {} lines, git blame says {}", ours.len(), blame.len());
        }
        total += blame.len();
        same += blame.iter().zip(ours.iter()).filter(|(b, o)| index.get(*b) == Some(*o)).count();
    }
    Ok((same, total))
}
