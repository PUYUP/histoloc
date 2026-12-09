//! Worker loop and job handlers.

use crate::churn;
use crate::db::{self, Job, PgMemo};
use crate::git::{self, Oid, Scratch};
use crate::life;
use crate::scan::{self, ScanOpts};
use anyhow::{anyhow, bail, Result};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use postgres::Client;
use regex::Regex;
use postgres::fallible_iterator::FallibleIterator;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct Worker {
    pub main: Client,
    pub side: Client, // progress updates + LISTEN, so it is free while `main` is busy
    pub data_dir: PathBuf,
    pub id: String,
    pub opts: ScanOpts,
    pub batch: BatchCfg,
    /// churn stops while the disk has less free space than this
    pub min_free_bytes: u64,
    /// the job stopped halfway to let others in: queue it again for this source
    pub again: Option<i64>,
}

#[derive(Clone, Copy)]
pub struct BatchCfg {
    /// trees one worker may hold per batch (cold-scan size of a snapshot is the unit)
    pub tree_budget: i64,
    pub max: i64,
}

impl Worker {
    pub fn run(&mut self) -> Result<()> {
        self.side.batch_execute("LISTEN histoloc_jobs")?;
        eprintln!("worker {} ready", self.id);
        loop {
            match db::claim(&mut self.main, &self.id)? {
                Some(job) if job.kind == "scan_snapshot" => self.scan_jobs(job)?,
                Some(job) => self.handle(job)?,
                None => {
                    // sleep until a job is inserted (NOTIFY) or 30s pass (delayed retries)
                    let mut n = self.side.notifications();
                    let _ = n.timeout_iter(Duration::from_secs(30)).next();
                    while let Ok(Some(_)) = n.iter().next() {}
                }
            }
        }
    }

    fn handle(&mut self, job: Job) -> Result<()> {
        let t = Instant::now();
        eprintln!("job {} {} {}", job.id, job.kind, job.payload);
        let res = match job.kind.as_str() {
            "sync_source" => self.sync_source(&job),
            "churn_source" => self.churn_source(&job),
            other => Err(anyhow!("unknown job type {other}")),
        };
        match res {
            Ok(()) => {
                db::finish(&mut self.main, job.id)?;
                if let Some(sid) = self.again.take() {
                    self.main.execute(
                        "INSERT INTO jobs (type, payload, dedup_key, priority)
                         SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 150 + priority FROM sources WHERE id = $1
                         ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING",
                        &[&sid],
                    )?;
                }
                eprintln!("job {} done in {:.1}s", job.id, t.elapsed().as_secs_f32());
            }
            Err(e) => {
                self.again = None;
                let msg = format!("{e:#}");
                eprintln!("job {} failed: {msg}", job.id);
                let retry = db::fail(&mut self.main, &job, &msg)?;
                if !retry {
                    self.record_final_failure(&job, &msg)?;
                }
            }
        }
        Ok(())
    }

    fn record_final_failure(&mut self, job: &Job, msg: &str) -> Result<()> {
        // a second count that fails leaves the first one in place
        let again = job.payload["again"].as_bool() == Some(true);
        if let Some(id) = job.payload.get("snapshot_id").and_then(|v| v.as_i64()).filter(|_| !again) {
            self.main.execute(
                "UPDATE snapshots SET status = 'failed', error = $2 WHERE id = $1",
                &[&id, &msg],
            )?;
        }
        if let Some(id) = job.payload.get("source_id").and_then(|v| v.as_i64()) {
            self.main.execute(
                "UPDATE sources SET last_error = $2, last_checked_at = now() WHERE id = $1",
                &[&id, &msg],
            )?;
        }
        Ok(())
    }

    fn progress(&mut self, job: i64, msg: &str) {
        let _ = db::progress(&mut self.side, job, msg);
    }

    // ---------------------------------------------------------------- sync_source

    fn sync_source(&mut self, job: &Job) -> Result<()> {
        let sid = job.payload["source_id"].as_i64().ok_or_else(|| anyhow!("source_id missing"))?;
        let r = self.main.query_one(
            "SELECT r.id, r.url, s.tag_pattern, s.max_tags, s.include_head, s.sample_daily,
                    s.sample_since, s.sample_until, s.priority, r.default_branch, s.tag_select
               FROM sources s JOIN repos r ON r.id = s.repo_id WHERE s.id = $1",
            &[&sid],
        )?;
        let repo_id: i64 = r.get(0);
        let url: String = r.get(1);
        let tag_pattern: Option<String> = r.get(2);
        let max_tags: i32 = r.get(3);
        let include_head: bool = r.get(4);
        let sample_daily: bool = r.get(5);
        let since: Option<NaiveDate> = r.get(6);
        let until: Option<NaiveDate> = r.get(7);
        let priority: i32 = r.get(8);
        let tag_select: String = r.get(10);

        self.progress(job.id, "listing remote refs");
        let refs = git::ls_remote(&url)?;
        let branch = refs.head_branch.clone().or(r.get(9)).unwrap_or_else(|| "main".into());
        self.main.execute(
            "UPDATE repos SET default_branch = $2 WHERE id = $1",
            &[&repo_id, &branch],
        )?;

        let mut rows: Vec<SnapRow> = Vec::new();

        // tags
        let re = match tag_pattern.as_deref() {
            None => Some(Regex::new(".*")?),
            Some("") => None,
            Some(p) => Some(Regex::new(p)?),
        };
        if let Some(re) = re {
            let matched: Vec<_> = refs.tags.iter().filter(|(n, _)| re.is_match(n)).cloned().collect();
            let tags = select_tags(matched, &tag_select)?;
            if max_tags > 0 && tags.len() > max_tags as usize {
                bail!("{} tags match, limit is {max_tags}; narrow tag_pattern or ask an admin", tags.len());
            }
            for (name, sha) in tags {
                let (ma, mi, pa, pre) = parse_version(&name);
                rows.push(SnapRow { kind: "tag", name, sha, v: [ma, mi, pa], pre, at: None });
            }
        }

        // HEAD of the default branch = "today"
        if include_head {
            if let Some(sha) = refs.head_sha {
                rows.push(SnapRow { kind: "head", name: "HEAD".into(), sha, v: [None; 3], pre: false, at: None });
            }
        }

        // last first-parent commit of every UTC day
        if sample_daily {
            self.progress(job.id, "updating commit history (treeless)");
            let meta = self.data_dir.join("meta").join(format!("source-{sid}.git"));
            git::update_meta_repo(&meta, &url, &branch)?;
            let mut days: BTreeMap<NaiveDate, (Oid, i64)> = BTreeMap::new();
            for (sha, ts) in git::first_parent_log(&meta, &branch)? {
                let Some(dt) = Utc.timestamp_opt(ts, 0).single() else { continue };
                let d = dt.date_naive();
                if since.is_some_and(|s| d < s) || until.is_some_and(|u| d > u) {
                    continue;
                }
                days.entry(d).or_insert((sha, ts)); // log is newest first -> first seen = last of day
            }
            for (d, (sha, ts)) in days {
                rows.push(SnapRow {
                    kind: "daily",
                    name: d.to_string(),
                    sha,
                    v: [None; 3],
                    pre: false,
                    at: Utc.timestamp_opt(ts, 0).single(),
                });
            }
        }

        self.progress(job.id, &format!("upserting {} snapshots", rows.len()));
        upsert_snapshots(&mut self.main, sid, &rows)?;

        let n = self.main.execute(
            "INSERT INTO jobs (type, payload, dedup_key, priority)
             SELECT 'scan_snapshot', jsonb_build_object('snapshot_id', sn.id), 'scan:' || sn.id,
                    $2 + CASE sn.kind WHEN 'head' THEN 300 WHEN 'tag' THEN 200 ELSE 100 END
               FROM snapshots sn
              WHERE sn.source_id = $1 AND sn.status = 'pending'
              ORDER BY sn.kind = 'head' DESC, sn.v_major DESC NULLS LAST, sn.v_minor DESC NULLS LAST,
                       sn.v_patch DESC NULLS LAST, sn.ref_name DESC
             ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING",
            &[&sid, &priority],
        )?;
        self.main.execute(
            "INSERT INTO jobs (type, payload, dedup_key, priority)
             SELECT 'churn_source', jsonb_build_object('source_id', id), 'churn:' || id, 150 + priority
               FROM sources WHERE id = $1 AND churn
             ON CONFLICT (dedup_key) WHERE status IN ('queued', 'running') DO NOTHING",
            &[&sid],
        )?;
        self.main.execute(
            "UPDATE sources SET last_checked_at = now(), last_error = NULL WHERE id = $1",
            &[&sid],
        )?;
        self.progress(job.id, &format!("{} snapshots, {n} scans queued", rows.len()));
        Ok(())
    }

    // ------------------------------------------------------------------ churn_source

    fn churn_source(&mut self, job: &Job) -> Result<()> {
        let sid = job.payload["source_id"].as_i64().ok_or_else(|| anyhow!("source_id missing"))?;
        let r = self.main.query_one(
            "SELECT r.url, r.default_branch, s.path_prefixes, s.component_root, s.churn,
                    s.sample_since, s.sample_until, s.markdown_docs, s.churn_since, s.line_rules
               FROM sources s JOIN repos r ON r.id = s.repo_id WHERE s.id = $1",
            &[&sid],
        )?;
        let url: String = r.get(0);
        let branch: String = r.get::<_, Option<String>>(1).unwrap_or_else(|| "main".into());
        if !r.get::<_, bool>(4) {
            return Ok(());
        }
        let since: Option<NaiveDate> = r.get(5);
        let until: Option<NaiveDate> = r.get(6);
        let churn_since: Option<NaiveDate> = r.get(8);
        let opts = churn::ChurnOpts {
            path_prefixes: r.get(2),
            component_root: r.get(3),
            markdown_docs: r.get(7),
            fetch_batch: self.opts.fetch_batch,
            max_blob_bytes: self.opts.max_blob_bytes,
            rules: r.get(9),
        };

        self.check_disk()?;
        self.progress(job.id, "churn: updating blobless mirror");
        let mirror = Scratch::mirror(&self.data_dir.join("mirror").join(format!("source-{sid}.git")), &url, &branch)?;

        // every first-parent commit vs its first parent (project timeline, merges included) and
        // every non-merge commit that came in through a merge vs its own parent (people stats)
        let in_range = |ts: i64| {
            let d = Utc.timestamp_opt(ts, 0).single().map(|a| a.date_naive());
            !d.is_some_and(|d| since.max(churn_since).is_some_and(|s| d < s) || until.is_some_and(|u| d > u))
        };
        let first = mirror.first_parent_commits(&branch)?;
        let on_chain: std::collections::HashSet<Oid> = first.iter().map(|c| c.sha).collect();
        let side: Vec<git::CommitLine> = mirror
            .non_merge_commits(&branch)?
            .into_iter()
            .filter(|c| !on_chain.contains(&c.sha))
            .collect();
        for (kind, list) in [("commit", &first), ("side", &side)] {
            let list: Vec<&git::CommitLine> = list.iter().filter(|c| in_range(c.ts)).collect();
            for chunk in list.chunks(5000) {
                let news: Vec<&[u8]> = chunk.iter().map(|c| c.sha.as_slice()).collect();
                let bases: Vec<Vec<u8>> = chunk.iter().map(|c| c.parent.map(|p| p.to_vec()).unwrap_or_default()).collect();
                let ats: Vec<Option<DateTime<Utc>>> = chunk.iter().map(|c| Utc.timestamp_opt(c.ts, 0).single()).collect();
                let merges: Vec<bool> = chunk.iter().map(|c| c.parents > 1).collect();
                self.main.execute(
                    "INSERT INTO churn_pairs (source_id, kind, new_sha, base_sha, committed_at, is_merge)
                     SELECT $1, $6, n, b, a, m FROM unnest($2::bytea[], $3::bytea[], $4::timestamptz[], $5::bool[]) AS t(n, b, a, m)
                     ON CONFLICT (source_id, kind, snapshot_id, new_sha, base_sha) DO UPDATE SET is_merge = EXCLUDED.is_merge
                     WHERE churn_pairs.is_merge <> EXCLUDED.is_merge",
                    &[&sid, &news, &bases, &ats, &merges, &kind],
                )?;
            }
        }
        self.progress(job.id, "churn: reading authors");
        let wanted: std::collections::HashSet<Oid> =
            first.iter().chain(&side).filter(|c| in_range(c.ts)).map(|c| c.sha).collect();
        self.update_authors(sid, &mirror, &branch, &wanted)?;
        let huge = first.len() > 100_000;
        drop((first, on_chain, side, wanted)); // large for repositories with millions of commits
        self.register_snapshot_pairs(sid, churn_since)?;

        let total: i64 = self
            .main
            .query_one("SELECT count(*) FROM churn_pairs WHERE source_id = $1 AND status = 'pending'", &[&sid])?
            .get(0);
        let mut done = 0i64;
        loop {
            self.check_disk()?;
            // snapshot pairs first (release table), then first-parent commits, then merged-in commits
            let mut rows = self.main.query(
                "SELECT id, new_sha, base_sha, kind IN ('commit', 'side') FROM churn_pairs WHERE source_id = $1 AND status = 'pending'
                  ORDER BY CASE kind WHEN 'commit' THEN 1 WHEN 'side' THEN 2 ELSE 0 END, committed_at DESC NULLS LAST, id LIMIT 500",
                &[&sid],
            )?;
            if rows.is_empty() {
                break;
            }
            // two releases of Chromium differ in 100,000 files: a few at a time fit in memory
            if huge && !rows[0].get::<_, bool>(3) {
                rows.truncate(10);
            }
            let commit_ids: std::collections::HashSet<i64> =
                rows.iter().filter(|r| r.get::<_, bool>(3)).map(|r| r.get(0)).collect();
            let pairs: Vec<churn::Pair> = rows
                .iter()
                .map(|r| {
                    let (n, b): (Vec<u8>, Vec<u8>) = (r.get(1), r.get(2));
                    churn::Pair {
                        id: r.get(0),
                        new: n.as_slice().try_into().unwrap_or([0; 20]),
                        base: if b.is_empty() { None } else { b.as_slice().try_into().ok() },
                    }
                })
                .collect();
            match self.compute_churn(&mirror, &pairs, &opts, job.id, &commit_ids) {
                Ok(()) => {}
                // offline: leave the pairs pending, the job is retried later
                Err(e) if !git::reachable(&url) => return Err(e.context("remote not reachable")),
                Err(e) if pairs.len() > 1 => {
                    // isolate the bad pair(s): retry one by one
                    eprintln!("churn chunk failed ({e:#}); retrying pairs one by one");
                    for p in &pairs {
                        if let Err(e) = self.compute_churn(&mirror, std::slice::from_ref(p), &opts, job.id, &commit_ids) {
                            if !git::reachable(&url) {
                                return Err(e.context("remote not reachable"));
                            }
                            self.main.execute(
                                "UPDATE churn_pairs SET status = 'failed', error = $2 WHERE id = $1",
                                &[&p.id, &format!("{e:#}")],
                            )?;
                        }
                    }
                }
                Err(e) => {
                    self.main.execute(
                        "UPDATE churn_pairs SET status = 'failed', error = $2 WHERE id = $1",
                        &[&pairs[0].id, &format!("{e:#}")],
                    )?;
                }
            }
            done += pairs.len() as i64;
            self.progress(job.id, &format!("churn: {}/{} pairs", done.min(total), total));
        }
        self.myers_source(job, sid, &mirror, &branch, &opts, since.max(churn_since), until)?;
        if opts.path_prefixes.iter().all(|p| p.is_empty()) && churn_since.is_none() {
            self.life_source(job, sid, &mirror, &branch)?;
        }
        Ok(())
    }

    /// Fill line_births, line_deaths, file_names and file_ages (db/migrations/014, 015, 017). Only
    /// commits not seen before are downloaded; the replay always covers everything. It takes
    /// seconds, or minutes for repositories with more than 100,000 commits (`big`). Those are
    /// downloaded in slices of SLICE, replayed once a day and stored by week instead of commit.
    fn life_source(&mut self, job: &Job, sid: i64, mirror: &Scratch, branch: &str) -> Result<()> {
        const BIG: u64 = 100_000;
        const SLICE: Duration = Duration::from_secs(90 * 60);
        let r = self.main.query_one(
            "SELECT life_head, life_ver, life_max, life_own, life_at > now() - interval '20 hours' FROM sources WHERE id = $1",
            &[&sid],
        )?;
        let (done_head, ver): (Option<Vec<u8>>, i32) = (r.get(0), r.get(1));
        let scope = life::Scope { own: r.get(3) };
        let fresh = r.get::<_, Option<bool>>(4).unwrap_or(false);
        let count = mirror.commit_count(branch)?;
        if count > r.get::<_, i32>(2).max(0) as u64 {
            return Ok(());
        }
        let big = count > BIG;
        if ver == life::VER && done_head.is_some() && (done_head == mirror.head_of(branch)?.map(|h| h.to_vec()) || big && fresh) {
            return Ok(());
        }
        let commits = mirror.all_commits(branch)?;
        let Some(head) = commits.last() else { return Ok(()) };
        if ver != life::VER {
            self.main.execute("DELETE FROM commit_edits WHERE source_id = $1", &[&sid])?;
        }
        // set at once, so that an interrupted first run keeps what it has
        self.main.execute("UPDATE sources SET life_ver = $2 WHERE id = $1 AND life_ver <> $2", &[&sid, &life::VER])?;

        // a commit is complete when its last parent is there; all its rows are written together
        let mut known: std::collections::HashSet<Oid> = Default::default();
        let mut rows = self.main.query_raw("SELECT sha FROM commit_edits WHERE source_id = $1 AND parent = 0", &[&sid])?;
        while let Some(r) = rows.next()? {
            known.insert(r.get::<_, &[u8]>(0).try_into()?);
        }
        drop(rows);
        let todo: Vec<usize> = (0..commits.len()).filter(|&i| !known.contains(&commits[i].sha)).collect();
        drop(known);
        let mut count = commits.len() - todo.len();
        let total = commits.len();
        let min_free = self.min_free_bytes;
        let dir = self.data_dir.clone();
        let counts = |p: &str| scope.counts(p);
        let opts = life::EditOpts { fetch: true, max_blob: self.opts.max_blob_bytes, only: if big { Some(&counts) } else { None } };
        let started = Instant::now();
        for part in todo.chunks(6000) {
            if big && started.elapsed() > SLICE {
                self.again = Some(sid);
                self.progress(job.id, &format!("life of lines: {count}/{total} commits, to be continued"));
                return Ok(());
            }
            let (main, side) = (&mut self.main, &mut self.side);
            life::compute_edits(
                mirror,
                &commits,
                part,
                &opts,
                &mut |n| {
                    let free = git::free_bytes(&dir)?;
                    if free < min_free {
                        bail!("only {} MB disk space left, need {} MB (MIN_FREE_GB)", free >> 20, min_free >> 20);
                    }
                    let _ = db::progress(side, job.id, &format!("life of lines: {count}/{total} commits"));
                    count += n;
                    Ok(())
                },
                &mut |rows| {
                    let mut tx = main.transaction()?;
                    for part in rows.chunks(1000) {
                        let edits = part.iter().map(|r| serde_json::to_string(&r.2).map(|s| s.replace("\\u0000", ""))).collect::<Result<Vec<_>, _>>()?;
                        tx.execute(
                            "INSERT INTO commit_edits (source_id, sha, parent, edits)
                             SELECT $1, s, p, e FROM unnest($2::bytea[], $3::int2[], $4::text[]) AS t(s, p, e) ON CONFLICT DO NOTHING",
                            &[&sid, &part.iter().map(|r| r.0.as_slice()).collect::<Vec<_>>(), &part.iter().map(|r| r.1).collect::<Vec<_>>(), &edits],
                        )?;
                    }
                    tx.commit()?;
                    Ok(())
                },
            )?;
        }

        self.progress(job.id, "life of lines: replaying");
        // read a stretch at a time; the renames on the way are kept for the names of files
        let renames: std::cell::RefCell<std::collections::HashMap<usize, Vec<(String, String)>>> = Default::default();
        let life = {
            let main = std::cell::RefCell::new(&mut self.main);
            let side = std::cell::RefCell::new(&mut self.side);
            let ahead: std::cell::RefCell<std::collections::HashMap<(Oid, i16), String>> = Default::default();
            let upto = std::cell::Cell::new(0usize);
            life::replay(
                &commits,
                &|i, k| {
                    if i >= upto.get() {
                        let next = (i + 5000).min(commits.len());
                        let mut a = ahead.borrow_mut();
                        a.clear();
                        let shas: Vec<&[u8]> = commits[i..next].iter().map(|c| c.sha.as_slice()).collect();
                        for r in main.borrow_mut().query("SELECT sha, parent, edits FROM commit_edits WHERE source_id = $1 AND sha = ANY($2)", &[&sid, &shas])? {
                            a.insert((r.get::<_, &[u8]>(0).try_into()?, r.get(1)), r.get(2));
                        }
                        upto.set(next);
                        if big && i % 50_000 == 0 {
                            let _ = db::progress(&mut side.borrow_mut(), job.id, &format!("life of lines: replaying {i}/{total} commits"));
                        }
                    }
                    let a = ahead.borrow();
                    let e = a.get(&(commits[i].sha, k as i16)).ok_or_else(|| anyhow!("edits of {} missing", git::hex(&commits[i].sha)))?;
                    let files: Vec<life::FileEdit> = serde_json::from_str(e)?;
                    if k == 0 {
                        let moved: Vec<(String, String)> =
                            files.iter().filter_map(|f| Some((f.old.clone()?, f.new.clone()?))).filter(|(o, n)| o != n).collect();
                        if !moved.is_empty() {
                            renames.borrow_mut().insert(i, moved);
                        }
                    }
                    Ok(std::borrow::Cow::Owned(files))
                },
                &counts,
                big,
            )?
        };
        self.progress(job.id, "life of lines: files");
        let renames = renames.into_inner();
        let names = life::current_names(commits.len(), &|i| Ok(renames.get(&i).cloned().unwrap_or_default()), &|p| life.head.contains_key(p))?;
        drop(renames);
        let mut ages = life::file_ages(&life.head, &commits, &counts)?;
        self.progress(job.id, "life of lines: reading the oldest files");
        self.read_old_blocks(mirror, branch, &commits, &life.head, &mut ages)?;

        self.progress(job.id, "life of lines: saving");
        let day = |t: i64| DateTime::from_timestamp(t, 0).map(|d| d.date_naive()).ok_or_else(|| anyhow!("commit date out of range"));
        // by week there is no commit to name: the day stands in for it
        let key = |c: u32| if big { c.to_be_bytes().to_vec() } else { commits[c as usize].sha.to_vec() };
        let born = |c: u32| day(if big { c as i64 * 86_400 } else { commits[c as usize].time });
        let births: Vec<(u32, i64)> = life.births.iter().map(|(c, n)| (*c, *n)).collect();
        let deaths: Vec<(u32, i32, i64)> = life.deaths.iter().map(|((c, a), n)| (*c, *a, *n)).collect();
        let mut tx = self.main.transaction()?;
        tx.execute("DELETE FROM line_births WHERE source_id = $1", &[&sid])?; // and the deaths with them
        for part in births.chunks(20_000) {
            tx.execute(
                "INSERT INTO line_births (source_id, sha, day, lines) SELECT $1, s, d, n FROM unnest($2::bytea[], $3::date[], $4::int8[]) AS t(s, d, n)",
                &[
                    &sid,
                    &part.iter().map(|b| key(b.0)).collect::<Vec<_>>(),
                    &part.iter().map(|b| born(b.0)).collect::<Result<Vec<_>>>()?,
                    &part.iter().map(|b| b.1).collect::<Vec<_>>(),
                ],
            )?;
        }
        for part in deaths.chunks(20_000) {
            tx.execute(
                "INSERT INTO line_deaths (source_id, sha, age, lines) SELECT $1, s, a, n FROM unnest($2::bytea[], $3::int4[], $4::int8[]) AS t(s, a, n)",
                &[
                    &sid,
                    &part.iter().map(|d| key(d.0)).collect::<Vec<_>>(),
                    &part.iter().map(|d| d.1).collect::<Vec<_>>(),
                    &part.iter().map(|d| d.2).collect::<Vec<_>>(),
                ],
            )?;
        }
        // names and ages hardly change from one day to the next: write only what did
        tx.batch_execute(
            "CREATE TEMP TABLE new_names (LIKE file_names) ON COMMIT DROP; CREATE TEMP TABLE new_ages (LIKE file_ages) ON COMMIT DROP;",
        )?;
        for part in names.chunks(20_000) {
            tx.execute(
                "INSERT INTO new_names (source_id, path, now_path) SELECT $1, p, n FROM unnest($2::text[], $3::text[]) AS t(p, n)",
                &[&sid, &part.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), &part.iter().map(|x| x.1.as_str()).collect::<Vec<_>>()],
            )?;
        }
        let year_ago = Utc::now().date_naive() - chrono::Duration::days(365);
        for part in ages.chunks(20_000) {
            tx.execute(
                "INSERT INTO new_ages (source_id, path, month, lines, block_start, block_lines, block_sha, block_code, block_text)
                 SELECT $1, * FROM unnest($2::text[], $3::date[], $4::int4[], $5::int4[], $6::int4[], $7::bytea[], $8::int4[], $9::text[])",
                &[
                    &sid,
                    &part.iter().map(|a| a.path.as_str()).collect::<Vec<_>>(),
                    &part.iter().map(|a| a.month).collect::<Vec<_>>(),
                    &part.iter().map(|a| a.lines).collect::<Vec<_>>(),
                    &part.iter().map(|a| a.block.0).collect::<Vec<_>>(),
                    &part.iter().map(|a| a.block.1).collect::<Vec<_>>(),
                    &part.iter().map(|a| commits[a.block.2 as usize].sha.as_slice()).collect::<Vec<_>>(),
                    &part.iter().map(|a| a.block_code).collect::<Vec<_>>(),
                    &part.iter().map(|a| a.block_text.as_deref().filter(|_| a.month < year_ago)).collect::<Vec<_>>(),
                ],
            )?;
        }
        tx.batch_execute("ANALYZE new_names; ANALYZE new_ages;")?;
        for q in [
            "DELETE FROM file_names f WHERE source_id = $1 AND NOT EXISTS (SELECT 1 FROM new_names n WHERE n.path = f.path)",
            "INSERT INTO file_names SELECT * FROM new_names WHERE source_id = $1
             ON CONFLICT (source_id, path) DO UPDATE SET now_path = EXCLUDED.now_path WHERE file_names.now_path <> EXCLUDED.now_path",
            "DELETE FROM file_ages f WHERE source_id = $1 AND NOT EXISTS (SELECT 1 FROM new_ages n WHERE n.path = f.path AND n.month = f.month)",
            "INSERT INTO file_ages (source_id, path, month, lines, block_start, block_lines, block_sha, block_code, block_text)
             SELECT source_id, path, month, lines, block_start, block_lines, block_sha, block_code, block_text FROM new_ages WHERE source_id = $1
             ON CONFLICT (source_id, path, month) DO UPDATE
                SET lines = EXCLUDED.lines, block_start = EXCLUDED.block_start, block_lines = EXCLUDED.block_lines,
                    block_sha = EXCLUDED.block_sha, block_code = EXCLUDED.block_code, block_text = EXCLUDED.block_text
              WHERE (file_ages.lines, file_ages.block_start, file_ages.block_lines, file_ages.block_sha, file_ages.block_code, file_ages.block_text)
                    IS DISTINCT FROM (EXCLUDED.lines, EXCLUDED.block_start, EXCLUDED.block_lines, EXCLUDED.block_sha, EXCLUDED.block_code, EXCLUDED.block_text)",
        ] {
            tx.execute(q, &[&sid])?;
        }
        tx.execute(
            "UPDATE sources SET life_head = $2, life_day = $3, life_at = now() WHERE id = $1",
            &[&sid, &head.sha.as_slice(), &day(head.time)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Choose blocks with something to read in the files people are likely to see: those are
    /// downloaded for it, a few MB, and dropped again.
    fn read_old_blocks(&self, mirror: &Scratch, branch: &str, commits: &[life::Commit], head: &life::State, ages: &mut Vec<life::FileAge>) -> Result<()> {
        let wanted: std::collections::HashSet<String> = life::files_to_read(ages, Utc::now().date_naive()).into_iter().collect();
        if wanted.is_empty() {
            return Ok(());
        }
        let blobs: Vec<(String, Oid)> = mirror.files_at(branch)?.into_iter().filter(|f| wanted.contains(&f.0)).collect();
        let _temp = mirror.temp_packs()?;
        mirror.fetch_blobs(&blobs.iter().map(|b| b.1).collect::<std::collections::HashSet<_>>().into_iter().collect::<Vec<_>>())?;
        let mut cat = mirror.cat_file()?; // dropped before _temp
        let mut better: std::collections::HashMap<String, Vec<life::FileAge>> = Default::default();
        for (path, oid) in &blobs {
            if let Some(lines) = head.get(path) {
                better.insert(path.clone(), life::ages_of(path, lines, commits, Some(&cat.must(oid)?.data))?);
            }
        }
        ages.retain(|a| !better.contains_key(&a.path));
        ages.extend(better.into_values().flatten());
        Ok(())
    }

    /// Fill commit_lines and commit_files (see db/migrations/009 and 010). GitHub offers these numbers for
    /// repositories with fewer than 10,000 commits; larger ones would only cost downloads. Once
    /// complete, a repository keeps being updated when it grows past that.
    #[allow(clippy::too_many_arguments)]
    fn myers_source(
        &mut self,
        job: &Job,
        sid: i64,
        mirror: &Scratch,
        branch: &str,
        opts: &churn::ChurnOpts,
        since: Option<NaiveDate>,
        until: Option<NaiveDate>,
    ) -> Result<()> {
        const MAX_COMMITS: u64 = 10_000;
        const ROUND_BLOBS: usize = 5000;
        let ready: bool = self.main.query_one("SELECT myers FROM sources WHERE id = $1", &[&sid])?.get(0);
        // part of a repository cannot be compared with anything
        let whole = opts.path_prefixes.iter().all(|p| p.is_empty());
        let comp_segs: Vec<String> = opts.component_root.split('/').filter(|s| !s.is_empty()).map(str::to_string).collect();
        if !whole || (!ready && mirror.commit_count(branch)? >= MAX_COMMITS) {
            return Ok(());
        }
        let mut commits = mirror.author_days(branch)?;
        commits.retain(|c| {
            let d = Utc.timestamp_opt(c.2, 0).single().map(|a| a.date_naive());
            !d.is_some_and(|d| since.is_some_and(|s| d < s) || until.is_some_and(|u| d > u))
        });
        let all: Vec<&[u8]> = commits.iter().map(|c| c.0.as_slice()).collect();
        // commits that a force-push removed
        self.main.execute("DELETE FROM commit_lines WHERE source_id = $1 AND sha <> ALL($2)", &[&sid, &all])?;
        let known: std::collections::HashSet<Vec<u8>> = self
            .main
            .query("SELECT sha FROM commit_lines WHERE source_id = $1", &[&sid])?
            .iter()
            .map(|r| r.get(0))
            .collect();
        let todo: Vec<(Oid, NaiveDate)> =
            commits.iter().filter(|c| !known.contains(c.0.as_slice())).map(|c| (c.0, c.1)).collect();

        let mut done = 0;
        for group in todo.chunks(500) {
            let pairs: Vec<(Oid, Option<Oid>)> = group.iter().map(|c| (c.0, None)).collect();
            let changes = churn::commit_changes(&mirror.diff_tree(&pairs)?)?;
            let mut rest = group;
            while !rest.is_empty() {
                // as many commits as fit in one download round, at least one
                let mut need: std::collections::HashSet<Oid> = Default::default();
                let mut n = 0;
                while n < rest.len() {
                    let b = changes.get(&rest[n].0).map(|c| c.blobs.as_slice()).unwrap_or_default();
                    if n > 0 && need.len() + b.len() > ROUND_BLOBS {
                        break;
                    }
                    need.extend(b);
                    n += 1;
                }
                self.check_disk()?;
                let need: Vec<Oid> = need.into_iter().collect();
                let counts = {
                    let _temp = mirror.temp_packs()?;
                    for part in need.chunks(ROUND_BLOBS) {
                        mirror.fetch_blobs(part)?;
                    }
                    mirror.numstat(&rest[..n].iter().map(|c| c.0).collect::<Vec<_>>())?
                };
                let shas: Vec<&[u8]> = rest[..n].iter().map(|c| c.0.as_slice()).collect();
                let days: Vec<NaiveDate> = rest[..n].iter().map(|c| c.1).collect();
                let added: Vec<i64> = rest[..n].iter().map(|c| counts[&c.0].iter().map(|f| f.1).sum()).collect();
                let removed: Vec<i64> = rest[..n].iter().map(|c| counts[&c.0].iter().map(|f| f.2).sum()).collect();
                let files: Vec<(&[u8], &(String, i64, i64), churn::ChurnKey, String)> = rest[..n]
                    .iter()
                    .flat_map(|(c, _)| counts[c].iter().map(move |f| (c, f)))
                    .map(|(c, f)| {
                        let st = changes.get(c).and_then(|x| x.status.get(&f.0)).copied().unwrap_or('M');
                        (c.as_slice(), f, churn::bucket_of(&f.0, &comp_segs, opts.markdown_docs, opts.rules), st.to_string())
                    })
                    .collect();
                let mut tx = self.main.transaction()?;
                tx.execute(
                    "INSERT INTO commit_lines (source_id, sha, day, added, removed)
                     SELECT $1, s, d, a, r FROM unnest($2::bytea[], $3::date[], $4::int8[], $5::int8[]) AS t(s, d, a, r)
                     ON CONFLICT DO NOTHING",
                    &[&sid, &shas, &days, &added, &removed],
                )?;
                for part in files.chunks(20_000) {
                    tx.execute(
                        "INSERT INTO commit_files (source_id, sha, path, component, kind, language, status, added, removed)
                         SELECT $1, * FROM unnest($2::bytea[], $3::text[], $4::text[], $5::text[], $6::text[], $7::text[], $8::int8[], $9::int8[])
                         ON CONFLICT DO NOTHING",
                        &[
                            &sid,
                            &part.iter().map(|f| f.0).collect::<Vec<_>>(),
                            &part.iter().map(|f| f.1 .0.as_str()).collect::<Vec<_>>(),
                            &part.iter().map(|f| f.2 .0.as_str()).collect::<Vec<_>>(),
                            &part.iter().map(|f| f.2 .1.as_str()).collect::<Vec<_>>(),
                            &part.iter().map(|f| f.2 .2.as_str()).collect::<Vec<_>>(),
                            &part.iter().map(|f| f.3.as_str()).collect::<Vec<_>>(),
                            &part.iter().map(|f| f.1 .1).collect::<Vec<_>>(),
                            &part.iter().map(|f| f.1 .2).collect::<Vec<_>>(),
                        ],
                    )?;
                }
                tx.commit()?;
                done += n;
                rest = &rest[n..];
                self.progress(job.id, &format!("churn (Myers): {done}/{} commits", todo.len()));
            }
        }
        self.main.execute("UPDATE sources SET myers = true WHERE id = $1 AND NOT myers", &[&sid])?;
        Ok(())
    }

    fn check_disk(&self) -> Result<()> {
        std::fs::create_dir_all(&self.data_dir)?;
        let free = git::free_bytes(&self.data_dir)?;
        if free < self.min_free_bytes {
            bail!("only {} MB disk space left, churn needs {} MB (MIN_FREE_GB)", free >> 20, self.min_free_bytes >> 20);
        }
        Ok(())
    }

    fn compute_churn(
        &mut self,
        mirror: &Scratch,
        pairs: &[churn::Pair],
        opts: &churn::ChurnOpts,
        job_id: i64,
        commit_ids: &std::collections::HashSet<i64>,
    ) -> Result<()> {
        let side = &mut self.side;
        let mut progress = |m: String| {
            let _ = db::progress(side, job_id, &m);
        };
        let results = {
            let mut memo = PgMemo { c: &mut self.main, ver: crate::lines::memo_ver(opts.rules) };
            churn::compute(mirror, pairs, opts, &mut memo, &mut progress)?
        };
        let ids: Vec<i64> = results.iter().map(|r| r.0).collect();
        let (mut pid, mut comp, mut kind, mut lang) = (vec![], vec![], vec![], vec![]);
        let (mut fa, mut fr, mut fm, mut fmv) = (vec![], vec![], vec![], vec![]);
        let (mut la, mut lr, mut nc, mut ncm, mut nb, mut nt) = (vec![], vec![], vec![], vec![], vec![], vec![]);
        let (mut ca, mut cr) = (vec![], vec![]);
        // per-file rows, commits only
        let (mut f_pid, mut f_path, mut f_comp, mut f_kind, mut f_lang, mut f_st, mut f_a, mut f_r) =
            (vec![], vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
        for (id, _, files) in results.iter().filter(|r| commit_ids.contains(&r.0)) {
            for f in files {
                f_pid.push(*id);
                f_path.push(f.path.as_str());
                f_comp.push(f.component.as_str());
                f_kind.push(f.kind.as_str());
                f_lang.push(f.language.as_str());
                f_st.push(f.status.to_string());
                f_a.push(f.added);
                f_r.push(f.removed);
            }
        }
        for (id, map, _) in &results {
            for ((c, k, l), v) in map {
                pid.push(*id);
                comp.push(c.as_str());
                kind.push(k.as_str());
                lang.push(l.as_str());
                fa.push(v.files_added as i32);
                fr.push(v.files_removed as i32);
                fm.push(v.files_modified as i32);
                fmv.push(v.files_moved as i32);
                la.push(v.lines_added);
                lr.push(v.lines_removed);
                ca.push(v.code_added);
                cr.push(v.code_removed);
                nc.push(v.net_code);
                ncm.push(v.net_comment);
                nb.push(v.net_blank);
                nt.push(v.net_text);
            }
        }
        let mut tx = self.main.transaction()?;
        tx.execute("DELETE FROM churn_stats WHERE pair_id = ANY($1)", &[&ids])?;
        tx.execute(
            "INSERT INTO churn_stats (pair_id, component, kind, language, files_added, files_removed,
                    files_modified, files_moved, lines_added, lines_removed, net_code, net_comment, net_blank, net_text,
                    code_added, code_removed)
             SELECT * FROM unnest($1::int8[], $2::text[], $3::text[], $4::text[], $5::int4[], $6::int4[],
                                  $7::int4[], $8::int4[], $9::int8[], $10::int8[], $11::int8[], $12::int8[], $13::int8[], $14::int8[],
                                  $15::int8[], $16::int8[])",
            &[&pid, &comp, &kind, &lang, &fa, &fr, &fm, &fmv, &la, &lr, &nc, &ncm, &nb, &nt, &ca, &cr],
        )?;
        tx.execute("DELETE FROM churn_files WHERE pair_id = ANY($1)", &[&ids])?;
        tx.execute(
            "INSERT INTO churn_files (pair_id, path, component, kind, language, status, lines_added, lines_removed)
             SELECT * FROM unnest($1::int8[], $2::text[], $3::text[], $4::text[], $5::text[], $6::text[], $7::int8[], $8::int8[])
             ON CONFLICT DO NOTHING",
            &[&f_pid, &f_path, &f_comp, &f_kind, &f_lang, &f_st, &f_a, &f_r],
        )?;
        tx.execute("UPDATE churn_pairs SET status = 'done', error = NULL WHERE id = ANY($1)", &[&ids])?;
        tx.commit()?;
        Ok(())
    }

    /// Author (mailmap applied), bot flag, co-authors and title of the `wanted` commits. Identities are
    /// merged over the whole history, so they do not depend on how far churn goes back.
    fn update_authors(&mut self, sid: i64, mirror: &Scratch, branch: &str, wanted: &std::collections::HashSet<Oid>) -> Result<()> {
        let mut authors = mirror.commit_authors(branch)?;
        let marks = mirror.ai_marks(branch)?;
        // merge identities over the whole history (bots stay separate)
        // co-authors take part too, so "Claude Opus 5.5" under two emails becomes one person
        let people: Vec<(&str, &str)> = authors
            .iter()
            .flat_map(|a| std::iter::once((a.name.as_str(), a.email.as_str())).chain(a.coauthors.iter().map(|c| (c.0.as_str(), c.1.as_str()))))
            .filter(|(n, e)| !git::is_bot(n, e) && !git::is_ai(n, e))
            .collect();
        let ids = crate::identity::Identities::build(people.into_iter());
        // bots and AI agents never merge with people; every model and address of a tool is one identity
        let key = |name: &str, email: &str| {
            if let Some(tool) = git::ai_tool(name, email) {
                format!("ai:{tool}") // before is_bot: "claude[bot]" is an AI agent
            } else if git::is_bot(name, email) {
                format!("bot:{}", email.to_lowercase())
            } else {
                ids.key(name, email)
            }
        };
        authors.retain(|a| wanted.contains(&a.sha));
        for chunk in authors.chunks(5000) {
            let shas: Vec<&[u8]> = chunk.iter().map(|a| a.sha.as_slice()).collect();
            let keys: Vec<String> = chunk.iter().map(|a| key(&a.name, &a.email)).collect();
            let names: Vec<&str> = chunk.iter().map(|a| a.name.as_str()).collect();
            let bots: Vec<bool> = chunk.iter().map(|a| git::is_bot(&a.name, &a.email) && !git::is_ai(&a.name, &a.email)).collect();
            let titles: Vec<&str> = chunk.iter().map(|a| a.title.as_str()).collect();
            let co: Vec<serde_json::Value> = chunk
                .iter()
                .map(|a| {
                    serde_json::json!({
                        "k": a.coauthors.iter().map(|c| key(&c.0, &c.1)).collect::<Vec<_>>(),
                        "n": a.coauthors.iter().map(|c| c.0.clone()).collect::<Vec<_>>(),
                        // every tool the commit credits in whatever way, each once
                        "ai": std::iter::once((&a.name, &a.email)).chain(a.coauthors.iter().map(|c| (&c.0, &c.1)))
                            .filter_map(|(n, e)| git::ai_tool(n, e))
                            .chain(marks.get(&a.sha).into_iter().flatten().copied())
                            .collect::<std::collections::BTreeSet<_>>(),
                    })
                })
                .collect();
            self.main.execute(
                "UPDATE churn_pairs p
                    SET author_key = t.k, author_name = t.n, author_bot = t.b, title = t.title,
                        coauthor_keys = ARRAY(SELECT jsonb_array_elements_text(t.c->'k')),
                        coauthor_names = ARRAY(SELECT jsonb_array_elements_text(t.c->'n')),
                        ai_tools = ARRAY(SELECT jsonb_array_elements_text(t.c->'ai'))
                   FROM unnest($2::bytea[], $3::text[], $4::text[], $5::bool[], $6::jsonb[], $7::text[]) AS t(s, k, n, b, c, title)
                  WHERE p.source_id = $1 AND p.kind IN ('commit', 'side') AND p.snapshot_id IS NULL AND p.new_sha = t.s
                    AND (p.author_key IS DISTINCT FROM t.k OR p.author_name IS DISTINCT FROM t.n
                         OR p.author_bot <> t.b OR p.title IS DISTINCT FROM t.title OR p.coauthor_keys <> ARRAY(SELECT jsonb_array_elements_text(t.c->'k'))
                         OR p.ai_tools <> ARRAY(SELECT jsonb_array_elements_text(t.c->'ai')))",
                &[&sid, &shas, &keys, &names, &bots, &co, &titles],
            )?;
        }
        Ok(())
    }

    /// prev: daily vs previous day, HEAD vs last daily (or newest tag), tag vs previous
    /// version of the same major. major: first stable of each major vs the previous major's.
    /// With `since`, only for snapshots from that day on (their base may be older).
    fn register_snapshot_pairs(&mut self, sid: i64, since: Option<NaiveDate>) -> Result<()> {
        struct S {
            id: i64,
            kind: String,
            name: String,
            sha: Vec<u8>,
            v: (Option<i32>, Option<i32>, Option<i32>),
            pre: bool,
            at: Option<DateTime<Utc>>,
        }
        let snaps: Vec<S> = self
            .main
            .query(
                "SELECT id, kind, ref_name, commit_sha, v_major, v_minor, v_patch, prerelease, committed_at
                   FROM snapshots WHERE source_id = $1",
                &[&sid],
            )?
            .iter()
            .map(|r| S { id: r.get(0), kind: r.get(1), name: r.get(2), sha: r.get(3), v: (r.get(4), r.get(5), r.get(6)), pre: r.get(7), at: r.get(8) })
            .collect();
        let mut out: Vec<(&S, &'static str, &S)> = Vec::new(); // (snapshot, kind, base)

        let mut daily: Vec<&S> = snaps.iter().filter(|s| s.kind == "daily").collect();
        daily.sort_by(|a, b| a.name.cmp(&b.name));
        for w in daily.windows(2) {
            out.push((w[1], "prev", w[0]));
        }
        let mut tags: Vec<&S> = snaps.iter().filter(|s| s.kind == "tag" && s.v.0.is_some()).collect();
        tags.sort_by(|a, b| (a.v, !a.pre, &a.name).cmp(&(b.v, !b.pre, &b.name)));
        if let Some(head) = snaps.iter().find(|s| s.kind == "head") {
            if let Some(base) = daily.last().copied().or_else(|| tags.last().copied()) {
                out.push((head, "prev", base));
            }
        }
        for w in tags.windows(2) {
            if w[0].v.0 == w[1].v.0 {
                out.push((w[1], "prev", w[0]));
            }
        }
        let mut first_stable: BTreeMap<i32, &S> = BTreeMap::new();
        for t in tags.iter().filter(|t| !t.pre) {
            first_stable.entry(t.v.0.unwrap()).or_insert(t);
        }
        let firsts: Vec<&S> = first_stable.into_values().collect();
        for w in firsts.windows(2) {
            out.push((w[1], "major", w[0]));
        }

        if let Some(since) = since {
            out.retain(|o| o.0.at.is_some_and(|a| a.date_naive() >= since));
        }

        let snap_ids: Vec<i64> = out.iter().map(|o| o.0.id).collect();
        let kinds: Vec<&str> = out.iter().map(|o| o.1).collect();
        let news: Vec<&[u8]> = out.iter().map(|o| o.0.sha.as_slice()).collect();
        let bases: Vec<&[u8]> = out.iter().map(|o| o.2.sha.as_slice()).collect();
        let base_ids: Vec<i64> = out.iter().map(|o| o.2.id).collect();
        let mut tx = self.main.transaction()?;
        // drop pairs that no longer apply (HEAD moved, a new daily became the base, ...)
        tx.execute(
            "DELETE FROM churn_pairs p WHERE p.source_id = $1 AND p.kind IN ('prev', 'major')
               AND NOT EXISTS (SELECT 1 FROM unnest($2::int8[], $3::text[], $4::bytea[], $5::bytea[]) AS t(s, k, n, b)
                                WHERE t.s = p.snapshot_id AND t.k = p.kind AND t.n = p.new_sha AND t.b = p.base_sha)",
            &[&sid, &snap_ids, &kinds, &news, &bases],
        )?;
        tx.execute(
            "INSERT INTO churn_pairs (source_id, kind, new_sha, base_sha, snapshot_id, base_snapshot_id, committed_at)
             SELECT $1, k, n, b, s, bs, (SELECT committed_at FROM snapshots WHERE id = s)
               FROM unnest($2::int8[], $3::text[], $4::bytea[], $5::bytea[], $6::int8[]) AS t(s, k, n, b, bs)
             ON CONFLICT DO NOTHING",
            &[&sid, &snap_ids, &kinds, &news, &bases, &base_ids],
        )?;
        tx.commit()?;
        Ok(())
    }

    // ------------------------------------------------------ scan_snapshot (batched)

    /// Adaptive batch size: how many snapshots of this source fit in the tree budget,
    /// judged by its largest scan done alone (the cold one). Unknown sources start at 1.
    fn batch_size(&mut self, source_id: i64) -> Result<i64> {
        let row = self.main.query_one(
            "SELECT max((metrics->>'trees_total_visited')::bigint) FROM snapshots
              WHERE source_id = $1 AND status = 'done' AND metrics ? 'trees_total_visited'
                AND COALESCE((metrics->>'batch_size')::int, 1) = 1",
            &[&source_id],
        )?;
        let trees: Option<i64> = row.get(0);
        Ok(match trees {
            None => 1,
            Some(t) => (self.batch.tree_budget / t.max(1)).clamp(1, self.batch.max),
        })
    }

    /// `leader` was claimed by priority; it brings along queued snapshots of the same source.
    fn scan_jobs(&mut self, leader: Job) -> Result<()> {
        let t = Instant::now();
        let snap = leader.payload["snapshot_id"].as_i64().ok_or_else(|| anyhow!("snapshot_id missing"))?;
        let source_id: Option<i64> = self
            .main
            .query_opt("SELECT source_id FROM snapshots WHERE id = $1", &[&snap])?
            .map(|r| r.get(0));
        let Some(source_id) = source_id else {
            return self.job_failed(&leader, "snapshot no longer exists");
        };
        let n = self.batch_size(source_id)?;
        let mut jobs = vec![leader];
        if n > 1 {
            jobs.extend(db::claim_more_scans(&mut self.main, &self.id, source_id, n - 1)?);
        }
        let claimed = jobs.len();

        let mut todo: Vec<Todo> = Vec::new();
        for job in jobs {
            match self.prepare(&job) {
                Ok(Some(t)) => todo.push(t),
                Ok(None) => db::finish(&mut self.main, job.id)?,
                Err(e) => self.job_failed(&job, &format!("{e:#}"))?,
            }
        }
        if todo.is_empty() {
            return Ok(());
        }
        if let Err(e) = self.scan_group(&todo) {
            let msg = format!("{e:#}");
            if todo.len() == 1 {
                self.job_failed(&todo[0].job, &msg)?;
            } else {
                // never let one bad snapshot sink the others: retry them one by one
                eprintln!("batch of {} failed ({msg}); falling back to single scans", todo.len());
                for t in &todo {
                    if let Err(e) = self.scan_group(std::slice::from_ref(t)) {
                        self.job_failed(&t.job, &format!("{e:#}"))?;
                    }
                }
            }
        }
        eprintln!(
            "source {source_id}: batch of {claimed} ({} scanned) in {:.1}s",
            todo.len(),
            t.elapsed().as_secs_f32()
        );
        Ok(())
    }

    /// Resolve trivial cases without touching git. Some(..) = needs a scan.
    fn prepare(&mut self, job: &Job) -> Result<Option<Todo>> {
        let snap = job.payload["snapshot_id"].as_i64().ok_or_else(|| anyhow!("snapshot_id missing"))?;
        let r = self.main.query_one(
            "SELECT source_id, commit_sha, status FROM snapshots WHERE id = $1",
            &[&snap],
        )?;
        let source_id: i64 = r.get(0);
        let sha: Vec<u8> = r.get(1);
        let status: String = r.get(2);
        // a rule changed: count again although there is a result, which stays until the new one is there
        if job.payload["again"].as_bool() == Some(true) {
            return Ok(Some(Todo { job: job.clone(), snap, sha }));
        }
        if status == "done" {
            return Ok(None);
        }
        // same commit already scanned for this source (e.g. a tag that is also a daily sample)
        if let Some(other) = self.main.query_opt(
            "SELECT id FROM snapshots WHERE source_id = $1 AND commit_sha = $2 AND status = 'done' AND id <> $3 LIMIT 1",
            &[&source_id, &sha, &snap],
        )? {
            let other: i64 = other.get(0);
            let mut tx = self.main.transaction()?;
            tx.execute("DELETE FROM snapshot_stats WHERE snapshot_id = $1", &[&snap])?;
            tx.execute(
                "INSERT INTO snapshot_stats (snapshot_id, component, kind, language, files, code, comment, blank, text)
                 SELECT $1, component, kind, language, files, code, comment, blank, text
                   FROM snapshot_stats WHERE snapshot_id = $2",
                &[&snap, &other],
            )?;
            tx.execute(
                "UPDATE snapshots s SET status = o.status, committed_at = o.committed_at, scanned_at = now(),
                        scan_ms = 0, metrics = jsonb_build_object('copied_from', o.id), error = NULL
                   FROM snapshots o WHERE s.id = $1 AND o.id = $2",
                &[&snap, &other],
            )?;
            tx.commit()?;
            return Ok(None);
        }
        Ok(Some(Todo { job: job.clone(), snap, sha }))
    }

    /// One scratch repo, one tree fetch and shared blob fetches for the whole group.
    /// Err = the group as a whole failed; per-snapshot failures are recorded here.
    fn scan_group(&mut self, todo: &[Todo]) -> Result<()> {
        let r = self.main.query_one(
            "SELECT s.path_prefixes, s.component_root, r.url, s.markdown_docs, s.line_rules
               FROM snapshots sn JOIN sources s ON s.id = sn.source_id JOIN repos r ON r.id = s.repo_id
              WHERE sn.id = $1",
            &[&todo[0].snap],
        )?;
        let mut opts = self.opts.clone();
        opts.path_prefixes = r.get(0);
        opts.component_root = r.get(1);
        opts.markdown_docs = r.get(3);
        opts.rules = r.get(4);
        let url: String = r.get(2);

        let dir = self.data_dir.join("scratch").join(format!("batch-{}", todo[0].snap));
        let scratch = Scratch::create(&dir, &url, false)?;
        let revs: Vec<String> = todo.iter().map(|t| hex::encode(&t.sha)).collect();
        let side = &mut self.side;
        let leader = todo[0].job.id;
        let mut progress = |m: String| {
            let _ = db::progress(side, leader, &m);
        };
        let results = {
            let mut memo = PgMemo { c: &mut self.main, ver: crate::lines::memo_ver(opts.rules) };
            scan::scan_batch(&scratch, &revs, &opts, &mut memo, &mut progress)?
        };
        drop(scratch);

        let n = todo.len();
        for (t, res) in todo.iter().zip(results) {
            match res {
                Ok(res) => {
                    self.write_result(t.snap, &res, n)?;
                    db::finish(&mut self.main, t.job.id)?;
                }
                Err(e) => self.job_failed(&t.job, &format!("{e:#}"))?,
            }
        }
        Ok(())
    }

    fn write_result(&mut self, snap: i64, res: &scan::ScanResult, batch_n: usize) -> Result<()> {
        let status = if res.prefix_used.is_some() { "done" } else { "skipped" };
        let committed_at = Utc.timestamp_opt(res.committed_at, 0).single();
        let metrics = serde_json::to_value(&res.metrics)?;
        let scan_ms = (res.metrics.total_ms / batch_n.max(1) as u128) as i32; // amortized

        let mut comps = Vec::new();
        let mut kinds = Vec::new();
        let mut langs = Vec::new();
        let (mut files, mut code, mut comment, mut blank, mut text) = (vec![], vec![], vec![], vec![], vec![]);
        for ((c, k, l), v) in &res.stats {
            comps.push(c.as_str());
            kinds.push(k.as_str());
            langs.push(l.as_str());
            files.push(v.files);
            code.push(v.code);
            comment.push(v.comment);
            blank.push(v.blank);
            text.push(v.text);
        }
        let mut tx = self.main.transaction()?;
        tx.execute("DELETE FROM snapshot_stats WHERE snapshot_id = $1", &[&snap])?;
        tx.execute(
            "INSERT INTO snapshot_stats (snapshot_id, component, kind, language, files, code, comment, blank, text)
             SELECT $1, c, k, l, f, co, cm, b, t
               FROM unnest($2::text[], $3::text[], $4::text[], $5::int8[], $6::int8[], $7::int8[], $8::int8[], $9::int8[])
                    AS t(c, k, l, f, co, cm, b, t)",
            &[&snap, &comps, &kinds, &langs, &files, &code, &comment, &blank, &text],
        )?;
        tx.execute(
            "UPDATE snapshots SET status = $2, committed_at = COALESCE($3, committed_at), scanned_at = now(),
                    scan_ms = $4, metrics = $5 || jsonb_build_object('prefix', $6::text), error = NULL
              WHERE id = $1",
            &[&snap, &status, &committed_at, &scan_ms, &metrics, &res.prefix_used],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn job_failed(&mut self, job: &Job, msg: &str) -> Result<()> {
        eprintln!("job {} failed: {msg}", job.id);
        if !db::fail(&mut self.main, job, msg)? {
            self.record_final_failure(job, msg)?;
        }
        Ok(())
    }
}

struct Todo {
    job: Job,
    snap: i64,
    sha: Vec<u8>,
}

struct SnapRow {
    kind: &'static str,
    name: String,
    sha: Oid,
    v: [Option<i32>; 3],
    pre: bool,
    at: Option<DateTime<Utc>>,
}

fn upsert_snapshots(c: &mut Client, source_id: i64, rows: &[SnapRow]) -> Result<()> {
    for chunk in rows.chunks(5000) {
        let kinds: Vec<&str> = chunk.iter().map(|r| r.kind).collect();
        let names: Vec<&str> = chunk.iter().map(|r| r.name.as_str()).collect();
        let shas: Vec<&[u8]> = chunk.iter().map(|r| r.sha.as_slice()).collect();
        let ma: Vec<Option<i32>> = chunk.iter().map(|r| r.v[0]).collect();
        let mi: Vec<Option<i32>> = chunk.iter().map(|r| r.v[1]).collect();
        let pa: Vec<Option<i32>> = chunk.iter().map(|r| r.v[2]).collect();
        let pre: Vec<bool> = chunk.iter().map(|r| r.pre).collect();
        let at: Vec<Option<DateTime<Utc>>> = chunk.iter().map(|r| r.at).collect();
        c.execute(
            "INSERT INTO snapshots (source_id, kind, ref_name, commit_sha, v_major, v_minor, v_patch, prerelease, committed_at)
             SELECT $1, k, n, s, ma, mi, pa, pr, at
               FROM unnest($2::text[], $3::text[], $4::bytea[], $5::int4[], $6::int4[], $7::int4[], $8::bool[], $9::timestamptz[])
                    AS t(k, n, s, ma, mi, pa, pr, at)
             ON CONFLICT (source_id, kind, ref_name) DO UPDATE
                SET commit_sha = EXCLUDED.commit_sha,
                    committed_at = COALESCE(EXCLUDED.committed_at, snapshots.committed_at),
                    status = CASE WHEN snapshots.commit_sha = EXCLUDED.commit_sha
                                  THEN snapshots.status ELSE 'pending' END",
            &[&source_id, &kinds, &names, &shas, &ma, &mi, &pa, &pre, &at],
        )?;
    }
    Ok(())
}

/// all | first_per_major | last_per_major (by version order).
/// Chromium: `^\d+\.0\.\d+\.0$` + first_per_major = the first build of every milestone.
pub fn select_tags(mut tags: Vec<(String, Oid)>, mode: &str) -> Result<Vec<(String, Oid)>> {
    let key = |n: &str| {
        let (a, b, c, _) = parse_version(n);
        (a, b, c)
    };
    tags.sort_by(|x, y| key(&x.0).cmp(&key(&y.0)).then(x.0.cmp(&y.0)));
    let mut out: BTreeMap<Option<i32>, (String, Oid)> = BTreeMap::new();
    match mode {
        "all" => return Ok(tags),
        "first_per_major" => {
            for t in tags {
                out.entry(parse_version(&t.0).0).or_insert(t);
            }
        }
        "last_per_major" => {
            for t in tags {
                out.insert(parse_version(&t.0).0, t);
            }
        }
        other => bail!("unknown tag_select {other:?}"),
    }
    Ok(out.into_values().collect())
}

/// "v12.3.1" -> (12, 3, 1); "120.0.6099.0" -> (120, 0, 6099); "curl-8_5_0" -> (8, 5, 0); prerelease when alpha/beta/rc/dev.
pub fn parse_version(name: &str) -> (Option<i32>, Option<i32>, Option<i32>, bool) {
    static RE: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"(\d+)(?:[._](\d+))?(?:[._](\d+))?").unwrap());
    let re = &*RE;
    let lower = name.to_ascii_lowercase();
    let pre = ["alpha", "beta", "rc", "dev", "preview", "pre"].iter().any(|p| lower.contains(p));
    match re.captures(name) {
        Some(c) => {
            let g = |i| c.get(i).and_then(|m| m.as_str().parse().ok());
            (g(1), g(2), g(3), pre)
        }
        None => (None, None, None, pre),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_version;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v12.3.1"), (Some(12), Some(3), Some(1), false));
        assert_eq!(parse_version("v4.0.0-BETA3"), (Some(4), Some(0), Some(0), true));
        assert_eq!(parse_version("v3.2.0-beta-1"), (Some(3), Some(2), Some(0), true));
        assert_eq!(parse_version("curl-8_5_0"), (Some(8), Some(5), Some(0), false));
        assert_eq!(parse_version("REL9_6_24"), (Some(9), Some(6), Some(24), false));
        assert_eq!(parse_version("REL_17_2"), (Some(17), Some(2), None, false));
    }
}
