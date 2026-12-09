//! Scan snapshots (commits) using the content-addressed memo.
//!
//! A batch of snapshots from one source shares every network round trip:
//! 1. one fetch: commit + all trees of every snapshot (shallow, blobless)
//! 2. walk trees breadth-first from all roots; a tree whose sha is memoized is not opened
//! 3. blobs of new trees: memo lookup, fetch only unknown ones (batched), count, store
//! 4. compute + store stats of new trees (post-order)
//! 5. aggregate EACH snapshot from its own root tree per (component, kind, language)
//!
//! Batching changes transport only: step 5 reads each snapshot's own tree, and the
//! memo is keyed by content sha, so results are identical to scanning one by one.

use crate::classify::{self, Agg, BlobCounts, Counts, UNKNOWN_LANG};
use crate::git::{self, CatFile, Entry, EntryKind, Oid, Scratch};
use anyhow::{anyhow, bail, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

pub struct BlobRow {
    pub oid: Oid,
    pub lang: String,     // key it is kept under
    pub detected: String, // language
    pub counts: Counts,   // files is always 1
    pub bytes: i64,
}

pub trait Memo {
    fn known_trees(&mut self, oids: &[Oid]) -> Result<HashMap<Oid, Agg>>;
    fn known_blobs(&mut self, keys: &[(Oid, String)]) -> Result<BlobCounts<Oid>>;
    fn put_blobs(&mut self, rows: &[BlobRow]) -> Result<()>;
    fn put_trees(&mut self, rows: &[(Oid, Agg)]) -> Result<()>;
}

#[derive(Default)]
pub struct MemMemo {
    trees: HashMap<Oid, Agg>,
    blobs: BlobCounts<Oid>,
    diffs: HashMap<(Oid, Oid), (i64, i64)>,
    code_diffs: HashMap<crate::churn::CodeKey, (i64, i64)>,
}

impl crate::churn::DiffMemo for MemMemo {
    fn known_diffs(&mut self, keys: &[(Oid, Oid)]) -> Result<HashMap<(Oid, Oid), (i64, i64)>> {
        Ok(keys.iter().filter_map(|k| self.diffs.get(k).map(|d| (*k, *d))).collect())
    }
    fn put_diffs(&mut self, rows: &[((Oid, Oid), (i64, i64))]) -> Result<()> {
        self.diffs.extend(rows.iter().copied());
        Ok(())
    }
    fn known_code_diffs(&mut self, keys: &[crate::churn::CodeKey]) -> Result<HashMap<crate::churn::CodeKey, (i64, i64)>> {
        Ok(keys.iter().filter_map(|k| self.code_diffs.get(k).map(|d| (k.clone(), *d))).collect())
    }
    fn put_code_diffs(&mut self, rows: &[(crate::churn::CodeKey, (i64, i64))]) -> Result<()> {
        self.code_diffs.extend(rows.iter().cloned());
        Ok(())
    }
}

impl Memo for MemMemo {
    fn known_trees(&mut self, oids: &[Oid]) -> Result<HashMap<Oid, Agg>> {
        Ok(oids.iter().filter_map(|o| self.trees.get(o).map(|a| (*o, a.clone()))).collect())
    }
    fn known_blobs(&mut self, keys: &[(Oid, String)]) -> Result<BlobCounts<Oid>> {
        Ok(keys.iter().filter_map(|k| self.blobs.get(k).map(|c| (k.clone(), c.clone()))).collect())
    }
    fn put_blobs(&mut self, rows: &[BlobRow]) -> Result<()> {
        for r in rows {
            self.blobs.insert((r.oid, r.lang.clone()), (r.detected.clone(), r.counts));
        }
        Ok(())
    }
    fn put_trees(&mut self, rows: &[(Oid, Agg)]) -> Result<()> {
        for (o, a) in rows {
            self.trees.insert(*o, a.clone());
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct ScanOpts {
    pub path_prefixes: Vec<String>,
    pub component_root: String,
    /// report .md/.mdx outside special directories as docs (sources.markdown_docs)
    pub markdown_docs: bool,
    pub fetch_batch: usize,
    pub max_blob_bytes: usize,
    pub read_batch_bytes: usize,
    /// 1: languages known by name, lines of tokei. 2: every file as git counts it (`lines`).
    pub rules: i32,
}

impl Default for ScanOpts {
    fn default() -> Self {
        ScanOpts {
            path_prefixes: vec![String::new()],
            component_root: String::new(),
            markdown_docs: true,
            fetch_batch: 20_000,
            max_blob_bytes: 5 << 20,
            read_batch_bytes: 64 << 20,
            rules: 1,
        }
    }
}

/// Metrics of the batch the snapshot was scanned in (shared work is not split).
#[derive(Serialize, Default, Debug, Clone)]
pub struct Metrics {
    pub batch_size: usize,
    pub fetch_trees_ms: u128,
    pub scratch_bytes_after_trees: u64,
    pub scratch_bytes_peak: u64,
    pub trees_total_visited: usize,
    pub trees_memo_hits: usize,
    pub trees_new: usize,
    pub blobs_needed: usize,
    pub blobs_memo_hits: usize,
    pub blobs_fetched: usize,
    pub blob_bytes_fetched: u64,
    pub blobs_large_skipped: usize,
    pub fetch_blobs_ms: u128,
    pub count_ms: u128,
    pub total_ms: u128,
}

pub type StatKey = (String, String, String); // component, kind, language

pub struct ScanResult {
    pub commit: Oid,
    pub committed_at: i64,
    pub prefix_used: Option<String>,
    pub stats: HashMap<StatKey, Counts>,
    pub metrics: Metrics,
}

fn read_tree(cat: &mut CatFile, o: &Oid) -> Result<Vec<Entry>> {
    let obj = cat.must(o)?;
    if obj.kind != "tree" {
        bail!("{} is a {}, expected tree", git::hex(o), obj.kind);
    }
    git::parse_tree(&obj.data)
}

/// Follow `path` from `root`; returns the chain of trees, or None when a segment is missing.
fn resolve(cat: &mut CatFile, root: Oid, path: &str) -> Result<Option<Vec<Oid>>> {
    let mut chain = vec![root];
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        let es = read_tree(cat, chain.last().unwrap())?;
        match es.into_iter().find(|e| e.kind == EntryKind::Tree && e.name == seg) {
            Some(e) => chain.push(e.oid),
            None => return Ok(None),
        }
    }
    Ok(Some(chain))
}

/// Scan one revision (a batch of one).
pub fn scan(
    scratch: &Scratch,
    rev: &str,
    opts: &ScanOpts,
    memo: &mut dyn Memo,
    progress: &mut dyn FnMut(String),
) -> Result<ScanResult> {
    scan_batch(scratch, &[rev.to_string()], opts, memo, progress)?.pop().unwrap()
}

struct Snap {
    commit: Oid,
    committed_at: i64,
    start: Option<(String, Oid)>, // (prefix used, tree the scan starts from)
}

/// Scan several revisions of the same source. The outer Err means the whole batch
/// failed (network, memo); inner Errs are per-snapshot problems (missing commit ...).
pub fn scan_batch(
    scratch: &Scratch,
    revs: &[String],
    opts: &ScanOpts,
    memo: &mut dyn Memo,
    progress: &mut dyn FnMut(String),
) -> Result<Vec<Result<ScanResult>>> {
    let t_start = Instant::now();
    let mut m = Metrics { batch_size: revs.len(), ..Default::default() };

    // 1. commits + trees of every snapshot in one request
    let t = Instant::now();
    let fetched = scratch.fetch_snapshots(revs)?;
    m.fetch_trees_ms = t.elapsed().as_millis();
    m.scratch_bytes_after_trees = scratch.disk_bytes();
    m.scratch_bytes_peak = m.scratch_bytes_after_trees;
    progress(format!("{} snapshot(s): trees fetched ({} MB)", revs.len(), m.scratch_bytes_after_trees >> 20));

    let mut cat = scratch.cat_file()?;
    let mut snaps: Vec<Result<Snap>> = Vec::with_capacity(revs.len());
    for f in fetched {
        snaps.push((|| {
            let commit = f?;
            let obj = cat.get(&commit)?.ok_or_else(|| anyhow!("commit {} not fetched", git::hex(&commit)))?;
            if obj.kind != "commit" {
                bail!("{} is a {}, expected commit", git::hex(&commit), obj.kind);
            }
            let ci = git::parse_commit(&obj.data)?;
            let mut start = None;
            for p in &opts.path_prefixes {
                if let Some(chain) = resolve(&mut cat, ci.tree, p)? {
                    start = Some((p.clone(), *chain.last().unwrap()));
                    break;
                }
            }
            Ok(Snap { commit, committed_at: ci.committed_at, start })
        })());
    }

    // trees on the way to component_root are always opened (needed to split components)
    let comp_segs: Vec<String> =
        opts.component_root.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect();
    let mut forced: HashSet<Oid> = HashSet::new();
    let mut roots: Vec<Oid> = Vec::new();
    for s in snaps.iter().flatten() {
        if let Some((_, start)) = s.start {
            roots.push(start);
            forced.insert(start);
            if let Some(chain) = resolve(&mut cat, start, &opts.component_root)? {
                forced.extend(chain);
            }
        }
    }

    // 2. discover, shared by all snapshots of the batch
    let mut entries: HashMap<Oid, Vec<Entry>> = HashMap::new();
    let mut known: HashMap<Oid, Agg> = HashMap::new();
    let mut seen: HashSet<Oid> = HashSet::new();
    let mut frontier = roots.clone();
    while !frontier.is_empty() {
        frontier.retain(|o| seen.insert(*o));
        m.trees_total_visited += frontier.len();
        for chunk in frontier.chunks(5000) {
            known.extend(memo.known_trees(chunk)?);
        }
        let mut next = Vec::new();
        for o in &frontier {
            if known.contains_key(o) && !forced.contains(o) {
                m.trees_memo_hits += 1;
                continue;
            }
            let es = read_tree(&mut cat, o)?;
            next.extend(es.iter().filter(|e| e.kind == EntryKind::Tree).map(|e| e.oid));
            entries.insert(*o, es);
        }
        frontier = next;
    }
    m.trees_new = entries.keys().filter(|o| !known.contains_key(*o)).count();
    progress(format!("trees: {} new, {} memo hits", m.trees_new, m.trees_memo_hits));

    // 3. blobs
    let rules = opts.rules;
    let mut needs: Vec<(Oid, String)> = entries
        .values()
        .flatten()
        .filter(|e| counted(e.kind, rules))
        .filter_map(|e| classify::blob_key(rules, &e.name).map(|k| (e.oid, k)))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    needs.sort();
    m.blobs_needed = needs.len();
    let mut blob_known: BlobCounts<Oid> = HashMap::new();
    for chunk in needs.chunks(5000) {
        blob_known.extend(memo.known_blobs(&classify::stored_keys(rules, chunk))?);
    }
    m.blobs_memo_hits = blob_known.len();
    // one oid may be needed under several languages (same content, different extension)
    let mut by_oid: HashMap<Oid, Vec<String>> = HashMap::new();
    for (o, l) in needs.into_iter().filter(|k| classify::find(&blob_known, &k.0, &k.1).is_none()) {
        by_oid.entry(o).or_default().push(l);
    }
    let mut oids: Vec<Oid> = by_oid.keys().copied().collect();
    oids.sort();
    let total_missing = oids.len();
    progress(format!("blobs: {} needed, {} memo hits, {} to fetch", m.blobs_needed, m.blobs_memo_hits, total_missing));

    for (i, chunk) in oids.chunks(opts.fetch_batch.max(1)).enumerate() {
        let packs_before = scratch.pack_files();
        let t = Instant::now();
        scratch.fetch_blobs(chunk)?;
        m.fetch_blobs_ms += t.elapsed().as_millis();
        m.scratch_bytes_peak = m.scratch_bytes_peak.max(scratch.disk_bytes());

        let mut pending: Vec<(Oid, Vec<u8>)> = Vec::new();
        let mut pending_bytes = 0usize;
        let mut flush = |pending: &mut Vec<(Oid, Vec<u8>)>, m: &mut Metrics| -> Result<()> {
            let t = Instant::now();
            let rows: Vec<BlobRow> = pending
                .par_iter()
                .flat_map_iter(|(o, data)| {
                    let langs = by_oid.get(o).cloned().unwrap_or_default();
                    langs.into_iter().map(move |l| {
                        let (lang, detected, counts) = classify::count_blob(rules, &l, data, opts.max_blob_bytes);
                        BlobRow { oid: *o, lang, detected, counts, bytes: data.len() as i64 }
                    })
                })
                .collect();
            m.blobs_large_skipped += pending.iter().filter(|(_, d)| d.len() > opts.max_blob_bytes).count();
            m.count_ms += t.elapsed().as_millis();
            memo.put_blobs(&rows)?;
            for r in rows {
                blob_known.insert((r.oid, r.lang), (r.detected, r.counts));
            }
            pending.clear();
            Ok(())
        };
        for o in chunk {
            let obj = cat.get(o)?.ok_or_else(|| anyhow!("blob {} not delivered by remote", git::hex(o)))?;
            m.blobs_fetched += 1;
            m.blob_bytes_fetched += obj.data.len() as u64;
            pending_bytes += obj.data.len();
            pending.push((*o, obj.data));
            if pending_bytes >= opts.read_batch_bytes {
                flush(&mut pending, &mut m)?;
                pending_bytes = 0;
            }
        }
        flush(&mut pending, &mut m)?;
        // blobs are counted; drop their packs so disk stays bounded to trees + one batch
        scratch.remove_new_packs(&packs_before)?;
        // the old process still holds the deleted packs open, which keeps their disk space in use
        cat = scratch.cat_file()?;
        progress(format!(
            "blobs fetched {}/{} ({} MB)",
            ((i + 1) * opts.fetch_batch).min(total_missing),
            total_missing,
            m.blob_bytes_fetched >> 20
        ));
    }

    // 4. tree stats, post-order, shared
    let t = Instant::now();
    let mut computed: HashMap<Oid, Agg> = HashMap::new();
    for r in &roots {
        tree_agg(r, &entries, &known, &mut computed, &blob_known, rules)?;
    }
    let new_trees: Vec<(Oid, Agg)> = computed
        .iter()
        .filter(|(o, _)| !known.contains_key(*o))
        .map(|(o, a)| (*o, a.clone()))
        .collect();
    for chunk in new_trees.chunks(2000) {
        memo.put_trees(chunk)?;
    }
    m.count_ms += t.elapsed().as_millis();
    m.total_ms = t_start.elapsed().as_millis();

    // 5. per snapshot, each from its own root
    let ctx = AggCtx { rules, comp_segs: &comp_segs, markdown_docs: opts.markdown_docs, entries: &entries, known: &known, computed: &computed, blobs: &blob_known };
    let mut out = Vec::with_capacity(snaps.len());
    for s in snaps {
        out.push(s.and_then(|s| {
            let stats = match &s.start {
                Some((_, start)) => aggregate(&ctx, &mut cat, *start)?,
                None => HashMap::new(),
            };
            Ok(ScanResult {
                commit: s.commit,
                committed_at: s.committed_at,
                prefix_used: s.start.map(|(p, _)| p),
                stats,
                metrics: m.clone(),
            })
        }));
    }
    Ok(out)
}

/// Entries whose content is counted.
fn counted(k: EntryKind, _rules: i32) -> bool {
    k == EntryKind::Blob
}

/// Language and lines of a file entry; None for what is no file (trees, and with rules 1 links).
fn blob_counts(e: &Entry, blobs: &BlobCounts<Oid>, rules: i32) -> Result<Option<(String, Counts)>> {
    // git counts the path a link points to, and "Subproject commit <sha>", as one line; neither is a program
    if rules >= 2 && matches!(e.kind, EntryKind::Link | EntryKind::Submodule) {
        let lang = if e.kind == EntryKind::Link { "Link" } else { "Submodule" };
        return Ok(Some((lang.into(), Counts { files: 1, text: 1, ..Default::default() })));
    }
    if !counted(e.kind, rules) {
        return Ok(None);
    }
    Ok(Some(match classify::blob_key(rules, &e.name) {
        Some(l) => classify::find(blobs, &e.oid, &l).ok_or_else(|| anyhow!("blob {} not counted", git::hex(&e.oid)))?,
        None => (UNKNOWN_LANG.to_string(), Counts { files: 1, ..Default::default() }),
    }))
}

fn tree_agg(
    o: &Oid,
    entries: &HashMap<Oid, Vec<Entry>>,
    known: &HashMap<Oid, Agg>,
    computed: &mut HashMap<Oid, Agg>,
    blobs: &BlobCounts<Oid>,
    rules: i32,
) -> Result<Agg> {
    if let Some(a) = computed.get(o) {
        return Ok(a.clone());
    }
    let Some(es) = entries.get(o) else {
        return known.get(o).cloned().ok_or_else(|| anyhow!("tree {} not resolved", git::hex(o)));
    };
    let mut agg = Agg::default();
    for e in es {
        match e.kind {
            EntryKind::Tree => {
                let child = tree_agg(&e.oid, entries, known, computed, blobs, rules)?;
                agg.merge(&child, classify::dir_kind(&e.name));
            }
            _ => {
                if let Some((l, c)) = blob_counts(e, blobs, rules)? {
                    agg.add(&l, classify::file_kind(&e.name).unwrap_or("src"), &c);
                }
            }
        }
    }
    computed.insert(*o, agg.clone());
    Ok(agg)
}

struct AggCtx<'a> {
    rules: i32,
    comp_segs: &'a [String],
    markdown_docs: bool,
    entries: &'a HashMap<Oid, Vec<Entry>>,
    known: &'a HashMap<Oid, Agg>,
    computed: &'a HashMap<Oid, Agg>,
    blobs: &'a BlobCounts<Oid>,
}

/// Split one snapshot into components below `component_root`.
fn aggregate(ctx: &AggCtx, cat: &mut CatFile, start: Oid) -> Result<HashMap<StatKey, Counts>> {
    let agg_of = |o: &Oid| -> Result<&Agg> {
        ctx.computed.get(o).or_else(|| ctx.known.get(o)).ok_or_else(|| anyhow!("tree stats missing"))
    };
    let mut stats: HashMap<StatKey, Counts> = HashMap::new();
    let add_agg = |stats: &mut HashMap<StatKey, Counts>, comp: &str, a: &Agg, ov: Option<&str>| {
        for ((l, k), c) in &a.0 {
            let kind = classify::report_kind(ov.unwrap_or(k), l, ctx.markdown_docs);
            stats.entry((comp.to_string(), kind.to_string(), l.clone())).or_default().add(c);
        }
    };
    let segs = ctx.comp_segs;
    let mut stack: Vec<(Oid, usize, Option<&'static str>)> = vec![(start, 0, None)];
    while let Some((tree, level, inherited)) = stack.pop() {
        let es = match ctx.entries.get(&tree) {
            Some(es) => es.clone(),
            None => read_tree(cat, &tree)?,
        };
        let at_components = level >= segs.len();
        for e in &es {
            match e.kind {
                EntryKind::Tree => {
                    let ov = inherited.or(classify::dir_kind(&e.name));
                    if at_components {
                        add_agg(&mut stats, &e.name, agg_of(&e.oid)?, ov);
                    } else if e.name == segs[level] {
                        stack.push((e.oid, level + 1, ov));
                    } else {
                        // a directory outside component_root, e.g. "(tests)" or "(src/Other)"
                        let path = segs[..level].iter().chain([&e.name]).cloned().collect::<Vec<_>>().join("/");
                        add_agg(&mut stats, &format!("({path})"), agg_of(&e.oid)?, ov);
                    }
                }
                _ => {
                    let Some((l, c)) = blob_counts(e, ctx.blobs, ctx.rules)? else { continue };
                    // files directly in component_root -> "(root)"; beside the path to it -> "(<dir> files)"
                    let comp = if at_components {
                        "(root)".to_string()
                    } else if level == 0 {
                        "(top-level files)".to_string()
                    } else {
                        format!("({} files)", segs[..level].join("/"))
                    };
                    let kind = inherited.or(classify::file_kind(&e.name)).unwrap_or("src");
                    let kind = classify::report_kind(kind, &l, ctx.markdown_docs);
                    stats.entry((comp, kind.to_string(), l)).or_default().add(&c);
                }
            }
        }
    }
    Ok(stats)
}
