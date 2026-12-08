mod churn;
mod classify;
mod db;
mod git;
mod identity;
mod jobs;
mod langs;
mod langs2;
mod life;
mod lines;
mod scan;
mod scripts;

use anyhow::Result;
use clap::{Parser, Subcommand};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "histoloc-scanner", about = "Counts lines of code for every snapshot of a git repo")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Args, Clone)]
struct Common {
    /// Working directory for scratch repos and commit-history mirrors
    #[arg(long, env = "DATA_DIR", default_value = "./data")]
    data_dir: PathBuf,
    /// Threads used for counting
    #[arg(long, env = "THREADS", default_value_t = 2)]
    threads: usize,
    /// Blobs per fetch request
    #[arg(long, env = "FETCH_BATCH", default_value_t = 20_000)]
    fetch_batch: usize,
    /// Files larger than this are counted as 0 lines
    #[arg(long, env = "MAX_BLOB_MB", default_value_t = 5)]
    max_blob_mb: usize,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the job worker (reads the `jobs` table)
    Worker {
        #[command(flatten)]
        common: Common,
        #[arg(long, env = "DATABASE_URL")]
        database_url: String,
        #[arg(long, env = "WORKER_ID", default_value = "scanner-1")]
        worker_id: String,
        /// Scans running in parallel (network-bound, so > vCPU count is fine)
        #[arg(long, env = "CONCURRENCY", default_value_t = 2)]
        concurrency: usize,
        /// Trees one worker may hold per batch; batch size = budget / trees per snapshot
        #[arg(long, env = "BATCH_TREE_BUDGET", default_value_t = 100_000)]
        batch_tree_budget: i64,
        /// Upper bound of snapshots per batch
        #[arg(long, env = "BATCH_MAX", default_value_t = 100)]
        batch_max: i64,
        /// Churn pauses while the data disk has less free space than this
        #[arg(long, env = "MIN_FREE_GB", default_value_t = 10)]
        min_free_gb: u64,
    },
    /// PoC: scan one or more revisions without a database (in-memory memo) and print metrics
    Measure {
        #[command(flatten)]
        common: Common,
        #[arg(long)]
        url: String,
        /// Revision(s) to scan in order (branch, tag or sha). Later revs reuse the memo of earlier ones.
        #[arg(long = "rev", default_value = "HEAD")]
        revs: Vec<String>,
        /// Path prefix(es); first existing one wins. Default: repo root
        #[arg(long = "prefix")]
        prefixes: Vec<String>,
        #[arg(long, default_value = "")]
        component_root: String,
        /// Keep scratch repos on disk for inspection
        #[arg(long)]
        keep: bool,
        /// Print the result as JSON (one object per rev)
        #[arg(long)]
        json: bool,
        /// Line rules: 1 = languages by name, tokei; 2 = every file as git counts it
        #[arg(long, default_value_t = 1)]
        rules: i32,
    },
    /// Golden test: rescan snapshots already in the DB in batch mode with a fresh in-memory
    /// memo (independent recount) and require identical stats. Read-only.
    Verify {
        #[command(flatten)]
        common: Common,
        #[arg(long, env = "DATABASE_URL")]
        database_url: String,
        #[arg(long)]
        source_id: i64,
        #[arg(long, default_value_t = 200)]
        limit: i64,
        #[arg(long, default_value_t = 50)]
        batch: usize,
    },
    /// Golden test for churn: our line diff vs `git diff --numstat --diff-algorithm=histogram`
    /// on modified files taken from real history. Uses (and keeps) a blobless mirror.
    VerifyDiff {
        #[command(flatten)]
        common: Common,
        #[arg(long)]
        url: String,
        #[arg(long)]
        branch: String,
        #[arg(long, default_value_t = 300)]
        limit: usize,
    },
    /// Golden test for the life of lines: replay a local full clone and compare with `git blame`
    VerifyLife {
        #[arg(long)]
        repo: PathBuf,
        #[arg(long)]
        branch: String,
        #[arg(long, default_value_t = 150)]
        files: usize,
        /// as for repositories with more than 100,000 commits: source and test files only
        #[arg(long)]
        lean: bool,
    },
    /// How every line of a file is counted: c code, m comment, b blank, t text, then the line
    LineClasses {
        files: Vec<PathBuf>,
    },
    /// Golden test for the totals: every file of a commit must have as many lines as git counts
    VerifyLines {
        /// a local clone with the files of the commit
        #[arg(long)]
        repo: PathBuf,
        #[arg(long, default_value = "HEAD")]
        rev: String,
        /// Print every file: path, language, code, comment, blank, text, lines by git
        #[arg(long)]
        files: bool,
    },
    /// PoC: list remote refs and count tags matching a pattern (no download)
    Refs {
        #[arg(long)]
        url: String,
        #[arg(long = "pattern")]
        patterns: Vec<String>,
        /// Print the first/last N matching tags
        #[arg(long, default_value_t = 5)]
        show: usize,
    },
}

fn opts(c: &Common) -> scan::ScanOpts {
    scan::ScanOpts {
        fetch_batch: c.fetch_batch,
        max_blob_bytes: c.max_blob_mb << 20,
        ..Default::default()
    }
}

fn init_threads(n: usize) {
    let _ = rayon::ThreadPoolBuilder::new().num_threads(n.max(1)).build_global();
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Worker { common, database_url, worker_id, concurrency, batch_tree_budget, batch_max, min_free_gb } => {
            init_threads(common.threads);
            std::fs::create_dir_all(&common.data_dir)?;
            let n = db::recover(&mut db::connect(&database_url)?, &worker_id)?;
            if n > 0 {
                eprintln!("requeued {n} interrupted job(s)");
            }
            // snapshots that were being scanned when the process was killed
            let _ = std::fs::remove_dir_all(common.data_dir.join("scratch"));
            let batch = jobs::BatchCfg { tree_budget: batch_tree_budget, max: batch_max.max(1) };
            // any worker stopping (lost DB connection, panic ...) stops the process; docker restarts it
            let (tx, rx) = std::sync::mpsc::channel::<String>();
            for i in 0..concurrency.max(1) {
                let (url, common, id, tx) = (database_url.clone(), common.clone(), format!("{worker_id}-{i}"), tx.clone());
                std::thread::spawn(move || {
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
                        let mut w = jobs::Worker {
                            main: db::connect(&url)?,
                            side: db::connect(&url)?,
                            data_dir: common.data_dir.clone(),
                            id: id.clone(),
                            opts: opts(&common),
                            batch,
                            min_free_bytes: min_free_gb << 30,
                            again: None,
                        };
                        w.run()
                    }));
                    let msg = match res {
                        Ok(Ok(())) => format!("{id} exited"),
                        Ok(Err(e)) => format!("{id}: {e:#}"),
                        Err(_) => format!("{id} panicked"),
                    };
                    let _ = tx.send(msg);
                });
            }
            let msg = rx.recv().unwrap_or_default();
            eprintln!("worker stopped: {msg}");
            std::process::exit(1);
        }
        Cmd::Measure { common, url, revs, prefixes, component_root, keep, json, rules } => {
            init_threads(common.threads);
            let mut o = opts(&common);
            o.rules = rules;
            if !prefixes.is_empty() {
                o.path_prefixes = prefixes;
            }
            o.component_root = component_root;
            let mut memo = scan::MemMemo::default();
            for (i, rev) in revs.iter().enumerate() {
                let dir = common.data_dir.join("measure").join(format!("rev-{i}"));
                let scratch = git::Scratch::create(&dir, &url, keep)?;
                eprintln!("== {rev}");
                let r = scan::scan(&scratch, rev, &o, &mut memo, &mut |m| eprintln!("   {m}"))?;
                report(rev, &r, json);
            }
            Ok(())
        }
        Cmd::Verify { common, database_url, source_id, limit, batch } => {
            init_threads(common.threads);
            verify(&common, &database_url, source_id, limit, batch)
        }
        Cmd::VerifyDiff { common, url, branch, limit } => verify_diff(&common, &url, &branch, limit),
        Cmd::VerifyLines { repo, rev, files } => verify_lines(&repo, &rev, files),
        Cmd::LineClasses { files } => {
            for f in files {
                let d = std::fs::read(&f)?;
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                for (class, line) in lines::line_classes(&name, &d).iter().zip(d.split(|b| *b == b'\n')) {
                    println!("{} {}", b"btmc"[*class as usize] as char, String::from_utf8_lossy(line));
                }
            }
            Ok(())
        }
        Cmd::VerifyLife { repo, branch, files, lean } => {
            let t = std::time::Instant::now();
            let repo = git::Scratch::open(&repo);
            let commits = repo.all_commits(&branch)?;
            let mut e: HashMap<(git::Oid, i16), Vec<life::FileEdit>> = HashMap::new();
            let todo: Vec<usize> = (0..commits.len()).collect();
            life::compute_edits(&repo, &commits, &todo, &life::EditOpts { fetch: false, max_blob: 5 << 20, only: if lean { Some(&life::is_code) } else { None } }, &mut |_| Ok(()), &mut |v| {
                e.extend(v.into_iter().map(|(s, k, f)| ((s, k), f)));
                Ok(())
            })?;
            let t_edits = t.elapsed().as_secs_f32();
            let bytes: usize = e.values().map(|f| serde_json::to_string(f).map(|s| s.len()).unwrap_or(0)).sum();
            let t = std::time::Instant::now();
            let l = life::replay(&commits, &|i, k| Ok(std::borrow::Cow::Borrowed(&e[&(commits[i].sha, k as i16)][..])), &life::is_code, false)?;
            println!(
                "{} commits, edits {t_edits:.1}s ({} MB as JSON), replay {:.1}s, {} lines born, {} died",
                commits.len(), bytes >> 20, t.elapsed().as_secs_f32(), l.births.values().sum::<i64>(), l.deaths.values().sum::<i64>()
            );
            let (same, total) = life::verify(&repo, &branch, &commits, &l, files)?;
            println!("{same} of {total} lines as git blame = {:.2}%", 100.0 * same as f64 / total.max(1) as f64);
            Ok(())
        }
        Cmd::Refs { url, patterns, show } => {
            let t = std::time::Instant::now();
            let refs = git::ls_remote(&url)?;
            println!("default branch : {}", refs.head_branch.as_deref().unwrap_or("?"));
            println!("HEAD           : {}", refs.head_sha.map(|o| git::hex(&o)).unwrap_or_default());
            println!("tags total     : {}  ({:.1}s)", refs.tags.len(), t.elapsed().as_secs_f32());
            for p in patterns {
                let re = regex::Regex::new(&p)?;
                let mut m: Vec<&String> = refs.tags.iter().map(|t| &t.0).filter(|n| re.is_match(n)).collect();
                m.sort_by_key(|n| {
                    let (a, b, c, _) = jobs::parse_version(n);
                    (a, b, c, (*n).clone())
                });
                let all: Vec<(String, git::Oid)> = refs.tags.iter().filter(|t| re.is_match(&t.0)).cloned().collect();
                let first = jobs::select_tags(all, "first_per_major")?.len();
                println!("pattern {p:?}: {} tags ({first} with first_per_major)", m.len());
                if !m.is_empty() {
                    let head: Vec<_> = m.iter().take(show).collect();
                    let tail: Vec<_> = m.iter().rev().take(show).rev().collect();
                    println!("   first: {head:?}\n   last : {tail:?}");
                }
            }
            Ok(())
        }
    }
}

fn report(rev: &str, r: &scan::ScanResult, json: bool) {
    let mut by_lang: HashMap<&str, classify::Counts> = HashMap::new();
    let mut by_kind: HashMap<&str, classify::Counts> = HashMap::new();
    let mut by_comp: HashMap<&str, classify::Counts> = HashMap::new();
    let mut total = classify::Counts::default();
    for ((c, k, l), v) in &r.stats {
        by_lang.entry(l).or_default().add(v);
        by_kind.entry(k).or_default().add(v);
        by_comp.entry(c).or_default().add(v);
        total.add(v);
    }
    let top = |m: &HashMap<&str, classify::Counts>, n: usize| {
        let mut v: Vec<_> = m.iter().map(|(k, c)| (k.to_string(), *c)).collect();
        v.sort_by(|a, b| b.1.code.cmp(&a.1.code).then(b.1.files.cmp(&a.1.files)));
        v.truncate(n);
        v
    };
    if json {
        let j = serde_json::json!({
            "rev": rev,
            "commit": git::hex(&r.commit),
            "committed_at": r.committed_at,
            "prefix": r.prefix_used,
            "total": {"files": total.files, "code": total.code, "comment": total.comment, "blank": total.blank, "text": total.text},
            "metrics": r.metrics,
            "languages": top(&by_lang, 15).iter().map(|(k, c)| serde_json::json!([k, c.files, c.code, c.comment, c.blank])).collect::<Vec<_>>(),
            "kinds": top(&by_kind, 10).iter().map(|(k, c)| serde_json::json!([k, c.files, c.code])).collect::<Vec<_>>(),
            "components": top(&by_comp, 15).iter().map(|(k, c)| serde_json::json!([k, c.files, c.code])).collect::<Vec<_>>(),
        });
        println!("{j}");
        return;
    }
    let m = &r.metrics;
    let date = chrono::DateTime::from_timestamp(r.committed_at, 0).map(|d| d.to_rfc3339()).unwrap_or_default();
    println!("\n=== {rev}  commit {}  {date}", git::hex(&r.commit));
    match &r.prefix_used {
        None => {
            println!("    none of the path prefixes exist in this snapshot -> skipped");
            return;
        }
        Some(p) if !p.is_empty() => println!("    prefix      : {p}/"),
        _ => {}
    }
    println!(
        "    total       : {} files | code {} | comment {} | blank {}",
        total.files, total.code, total.comment, total.blank
    );
    println!(
        "    trees       : {} visited, {} new, {} memo hits   (fetch trees {} ms, {} MB on disk)",
        m.trees_total_visited, m.trees_new, m.trees_memo_hits, m.fetch_trees_ms, m.scratch_bytes_after_trees >> 20
    );
    println!(
        "    blobs       : {} needed, {} memo hits, {} fetched = {} MB  (fetch {} ms, {} large skipped)",
        m.blobs_needed, m.blobs_memo_hits, m.blobs_fetched, m.blob_bytes_fetched >> 20, m.fetch_blobs_ms, m.blobs_large_skipped
    );
    println!(
        "    time        : count {} ms, total {} ms, scratch peak {} MB",
        m.count_ms, m.total_ms, m.scratch_bytes_peak >> 20
    );
    println!(
        "    db rows new : ~{} blob_stats, ~{} tree_stats",
        m.blobs_fetched, m.trees_new
    );
    println!("    languages   :");
    for (k, c) in top(&by_lang, 12) {
        println!("       {k:<22} {:>8} files {:>11} code {:>10} comment", c.files, c.code, c.comment);
    }
    println!("    kinds       :");
    for (k, c) in top(&by_kind, 8) {
        println!("       {k:<22} {:>8} files {:>11} code", c.files, c.code);
    }
    println!("    components  :");
    for (k, c) in top(&by_comp, 12) {
        println!("       {k:<22} {:>8} files {:>11} code", c.files, c.code);
    }
}

fn verify(common: &Common, database_url: &str, source_id: i64, limit: i64, batch: usize) -> Result<()> {
    let mut c = db::connect(database_url)?;
    let src = c.query_one(
        "SELECT s.path_prefixes, s.component_root, r.url, s.markdown_docs, s.line_rules FROM sources s JOIN repos r ON r.id = s.repo_id WHERE s.id = $1",
        &[&source_id],
    )?;
    let mut o = opts(common);
    o.path_prefixes = src.get(0);
    o.component_root = src.get(1);
    o.markdown_docs = src.get(3);
    o.rules = src.get(4);
    let url: String = src.get(2);
    // baseline = snapshots scanned one at a time (no batch_size in metrics), not copies
    let snaps = c.query(
        "SELECT id, commit_sha, ref_name, scan_ms FROM snapshots
          WHERE source_id = $1 AND status = 'done' AND NOT (metrics ? 'copied_from')
            AND NOT (metrics ? 'batch_size')
          ORDER BY id LIMIT $2",
        &[&source_id, &limit],
    )?;
    if snaps.is_empty() {
        anyhow::bail!("no single-mode baseline snapshots for source {source_id}");
    }
    let baseline_ms: i64 = snaps.iter().map(|r| r.get::<_, Option<i32>>(3).unwrap_or(0) as i64).sum();
    eprintln!("verifying {} snapshots of {url} in batches of {batch}", snaps.len());

    let mut memo = scan::MemMemo::default();
    let (mut same, mut diff, mut errors) = (0, 0, 0);
    let t = std::time::Instant::now();
    for (bi, chunk) in snaps.chunks(batch.max(1)).enumerate() {
        let revs: Vec<String> = chunk.iter().map(|r| hex::encode(r.get::<_, Vec<u8>>(1))).collect();
        let dir = common.data_dir.join("verify").join(format!("batch-{bi}"));
        let scratch = git::Scratch::create(&dir, &url, false)?;
        let results = scan::scan_batch(&scratch, &revs, &o, &mut memo, &mut |_| {})?;
        for (row, res) in chunk.iter().zip(results) {
            let id: i64 = row.get(0);
            let name: String = row.get(2);
            let res = match res {
                Ok(r) => r,
                Err(e) => {
                    errors += 1;
                    println!("ERROR {name} (#{id}): {e:#}");
                    continue;
                }
            };
            let mut want: HashMap<(String, String, String), classify::Counts> = HashMap::new();
            for r in c.query(
                "SELECT component, kind, language, files, code, comment, blank, text FROM snapshot_stats WHERE snapshot_id = $1",
                &[&id],
            )? {
                want.insert(
                    (r.get(0), r.get(1), r.get(2)),
                    classify::Counts { files: r.get(3), code: r.get(4), comment: r.get(5), blank: r.get(6), text: r.get(7) },
                );
            }
            if want == res.stats {
                same += 1;
            } else {
                diff += 1;
                println!("DIFF  {name} (#{id})");
                let keys: std::collections::BTreeSet<_> = want.keys().chain(res.stats.keys()).collect();
                for k in keys.into_iter().filter(|k| want.get(*k) != res.stats.get(*k)).take(5) {
                    println!("      {k:?}: db={:?} batch={:?}", want.get(k), res.stats.get(k));
                }
            }
        }
        eprintln!("  batch {} done ({} snapshots, {:.1}s elapsed)", bi + 1, chunk.len(), t.elapsed().as_secs_f32());
    }
    let n = snaps.len() as f64;
    println!(
        "\n{same} identical, {diff} different, {errors} errors out of {}\nbatch mode : {:.0} ms/snapshot (cold, fresh memo)\nsingle mode: {:.0} ms/snapshot (baseline in DB)",
        snaps.len(),
        t.elapsed().as_millis() as f64 / n,
        baseline_ms as f64 / n
    );
    if diff > 0 || errors > 0 {
        std::process::exit(1);
    }
    Ok(())
}

fn verify_diff(common: &Common, url: &str, branch: &str, limit: usize) -> Result<()> {
    let dir = common.data_dir.join("verify-diff").join("mirror.git");
    let repo = git::Scratch::mirror(&dir, url, branch)?;
    // modified regular files along first-parent history, spread over the whole history
    let out = std::process::Command::new("git")
        .env("GIT_NO_LAZY_FETCH", "1")
        .arg("-C").arg(&dir)
        .args(["log", "--first-parent", "--diff-merges=first-parent", "--no-renames", "--raw", "--no-abbrev", "--format="])
        .arg(format!("refs/heads/{branch}"))
        .output()?;
    let mut pairs: Vec<(git::Oid, git::Oid, String)> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some((meta, path)) = line.split_once('\t') else { continue };
        let m: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        if m.len() == 5 && m[4] == "M" && m[0] == "100644" && m[1] == "100644" {
            pairs.push((git::oid_from_hex(m[2])?, git::oid_from_hex(m[3])?, path.to_string()));
        }
    }
    let step = (pairs.len() / limit.max(1)).max(1);
    let pairs: Vec<_> = pairs.into_iter().step_by(step).take(limit).collect();
    let oids: Vec<git::Oid> = pairs.iter().flat_map(|p| [p.0, p.1]).collect::<std::collections::HashSet<_>>().into_iter().collect();
    eprintln!("checking {} modified files ({} blobs)", pairs.len(), oids.len());
    repo.fetch_blobs(&oids)?;
    let mut cat = repo.cat_file()?;
    let (mut same, mut diff) = (0, 0);
    for (a, b, path) in &pairs {
        let ours = churn::line_diff(&cat.must(a)?.data, &cat.must(b)?.data);
        let o = std::process::Command::new("git")
            .env("GIT_NO_LAZY_FETCH", "1")
            .arg("-C").arg(&dir)
            .args(["diff", "--numstat", "--diff-algorithm=histogram", &git::hex(a), &git::hex(b)])
            .output()?;
        let txt = String::from_utf8_lossy(&o.stdout);
        let mut f = txt.split_whitespace();
        let theirs = match (f.next().and_then(|x| x.parse().ok()), f.next().and_then(|x| x.parse().ok())) {
            (Some(x), Some(y)) => (x, y),
            _ => (0, 0), // identical or binary
        };
        if ours == theirs {
            same += 1;
        } else {
            diff += 1;
            println!("DIFF {path}: ours +{} -{} git +{} -{}", ours.0, ours.1, theirs.0, theirs.1);
        }
    }
    println!("\n{same} identical, {diff} different out of {}", pairs.len());
    if diff > 0 {
        std::process::exit(1);
    }
    Ok(())
}

/// Lines per file of a commit, ours against `git diff --numstat` from the empty tree. Attributes are
/// switched off: a repository may use them to hide text files from its diffs.
fn verify_lines(dir: &std::path::Path, rev: &str, files: bool) -> Result<()> {
    const EMPTY: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";
    let git = |args: &[&str]| -> Result<Vec<u8>> {
        let o = std::process::Command::new("git").arg("-C").arg(dir).arg(format!("--attr-source={EMPTY}")).args(args).output()?;
        anyhow::ensure!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        Ok(o.stdout)
    };
    let mut want: HashMap<String, Option<i64>> = HashMap::new(); // None = binary
    for l in git(&["diff", "--numstat", "--no-renames", "-z", EMPTY, rev, "--"])?.split(|b| *b == 0).filter(|l| !l.is_empty()) {
        let l = String::from_utf8_lossy(l);
        let f: Vec<&str> = l.splitn(3, '\t').collect();
        want.insert(f[2].to_string(), f[0].parse().ok());
    }
    let repo = git::Scratch::open(dir);
    let mut cat = repo.cat_file()?;
    let (mut n, mut bad, mut binary) = (0, 0, 0);
    let mut sum = [0i64; 5]; // code, comment, blank, text, git
    for l in git(&["ls-tree", "-r", "-z", rev])?.split(|b| *b == 0).filter(|l| !l.is_empty()) {
        let l = String::from_utf8_lossy(l);
        let (meta, path) = l.split_once('\t').unwrap_or_default();
        let m: Vec<&str> = meta.split(' ').collect();
        let name = path.rsplit('/').next().unwrap_or(path);
        let (lang, c) = match m[0] {
            "120000" | "160000" => ("Link".to_string(), lines::Lines { text: 1, ..Default::default() }), // symbolic link, submodule
            _ => lines::count(name, &cat.must(&git::oid_from_hex(m[2])?)?.data),
        };
        let git_lines = want.get(path).copied().flatten();
        binary += (want.get(path) == Some(&None)) as i32;
        n += 1;
        let ours = c.total();
        for (s, v) in sum.iter_mut().zip([c.code, c.comment, c.blank, c.text, git_lines.unwrap_or(0)]) {
            *s += v;
        }
        bad += (ours != git_lines.unwrap_or(0)) as i32;
        if files {
            println!("{path}\t{lang}\t{}\t{}\t{}\t{}\t{}", c.code, c.comment, c.blank, c.text, git_lines.map_or("binary".into(), |x| x.to_string()));
        }
    }
    eprintln!("{n} files ({binary} binary): code {} + comment {} + blank {} + text {} = {}, git {}, {bad} file(s) differ", sum[0], sum[1], sum[2], sum[3], sum[..4].iter().sum::<i64>(), sum[4]);
    if bad > 0 {
        std::process::exit(1);
    }
    Ok(())
}
