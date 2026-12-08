//! Thin wrapper around the git CLI.
//!
//! Network operations (ls-remote, fetch) use the git CLI because it is the most
//! robust partial-clone client. Object reading uses one long-lived
//! `git cat-file --batch` process per repository.

use anyhow::{anyhow, bail, Context, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

pub type Oid = [u8; 20];

pub fn oid_from_hex(s: &str) -> Result<Oid> {
    let v = hex::decode(s.trim()).with_context(|| format!("bad sha {s:?}"))?;
    v.try_into().map_err(|_| anyhow!("sha must be 20 bytes: {s}"))
}

pub fn hex(oid: &Oid) -> String {
    hex::encode(oid)
}

/// Base command with hardened settings for untrusted remotes.
fn git() -> Command {
    let mut c = Command::new("git");
    c.env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1") // never fetch objects one by one behind our back
        .args(["-c", "protocol.allow=never", "-c", "protocol.https.allow=always"])
        .args(["-c", "core.hooksPath=/dev/null", "-c", "submodule.recurse=false"])
        // git waits forever on a connection that died silently; give up after 5 minutes without a byte
        .args(["-c", "http.lowSpeedLimit=1", "-c", "http.lowSpeedTime=300"])
        .stdin(Stdio::null());
    c
}

fn run(mut cmd: Command) -> Result<String> {
    let out = cmd.output().context("spawn git")?;
    if !out.status.success() {
        bail!(
            "git failed ({:?}): {}",
            cmd.get_args().collect::<Vec<_>>(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Some requests to GitHub are accepted and then never answered (seen: about 1 in 24), so small
/// requests give up after this many seconds without a byte and are sent again.
const STALL_SECS: &str = "30";
const ATTEMPTS: u32 = 5;

/// Errors worth another try, unlike a missing repository or commit.
fn is_transient(msg: &str) -> bool {
    ["Operation too slow", "unable to access", "RPC failed", "early EOF", "hung up", "unexpected disconnect", "timed out"]
        .iter()
        .any(|m| msg.contains(m))
}

fn with_retry<T>(mut f: impl FnMut() -> Result<T>) -> Result<T> {
    let mut attempt = 1;
    loop {
        match f() {
            Err(e) if attempt < ATTEMPTS && is_transient(&format!("{e:#}")) => {
                eprintln!("git request failed, trying again ({attempt}/{ATTEMPTS}): {}", format!("{e:#}").lines().last().unwrap_or_default());
                std::thread::sleep(std::time::Duration::from_secs(2 * attempt as u64));
                attempt += 1;
            }
            r => return r,
        }
    }
}

/// Run a small network request: short stall limit, retried.
fn run_net(mut make: impl FnMut() -> Command) -> Result<String> {
    with_retry(|| {
        let mut c = make();
        c.env("GIT_HTTP_LOW_SPEED_TIME", STALL_SECS);
        run(c)
    })
}

pub struct RemoteRefs {
    pub head_branch: Option<String>,
    pub head_sha: Option<Oid>,
    /// (tag name, sha the tag finally points to; peeled when annotated)
    pub tags: Vec<(String, Oid)>,
}

pub fn ls_remote(url: &str) -> Result<RemoteRefs> {
    let out = run_net(|| {
        let mut c = git();
        c.args(["ls-remote", "--symref", url, "HEAD", "refs/tags/*"]);
        c
    })?;
    let mut head_branch = None;
    let mut head_sha = None;
    let mut tags: std::collections::BTreeMap<String, Oid> = Default::default();
    let mut peeled: std::collections::HashMap<String, Oid> = Default::default();
    for line in out.lines() {
        if let Some(rest) = line.strip_prefix("ref: ") {
            if let Some((target, name)) = rest.split_once('\t') {
                if name == "HEAD" {
                    head_branch = target.strip_prefix("refs/heads/").map(str::to_string);
                }
            }
            continue;
        }
        let Some((sha, name)) = line.split_once('\t') else { continue };
        let Ok(oid) = oid_from_hex(sha) else { continue };
        if name == "HEAD" {
            head_sha = Some(oid);
        } else if let Some(tag) = name.strip_prefix("refs/tags/") {
            match tag.strip_suffix("^{}") {
                Some(t) => {
                    peeled.insert(t.to_string(), oid);
                }
                None => {
                    tags.insert(tag.to_string(), oid);
                }
            }
        }
    }
    let tags = tags
        .into_iter()
        .map(|(n, o)| {
            let o = peeled.get(&n).copied().unwrap_or(o);
            (n, o)
        })
        .collect();
    Ok(RemoteRefs { head_branch, head_sha, tags })
}

/// A throw-away bare repo used for exactly one snapshot:
/// commit + all trees (shallow, blobless), then only the blobs we have never counted.
pub struct Scratch {
    pub dir: PathBuf,
    keep: bool,
}

impl Scratch {
    pub fn create(dir: &Path, url: &str, keep: bool) -> Result<Self> {
        if dir.exists() {
            std::fs::remove_dir_all(dir)?;
        }
        std::fs::create_dir_all(dir)?;
        let s = Scratch { dir: dir.to_path_buf(), keep };
        let mut c = git();
        c.args(["init", "--bare", "-q"]).arg(dir);
        run(c)?;
        for (k, v) in [
            ("core.repositoryformatversion", "1"),
            ("extensions.partialClone", "origin"),
            ("remote.origin.url", url),
            ("remote.origin.promisor", "true"),
            ("remote.origin.partialclonefilter", "blob:none"),
        ] {
            let mut c = s.cmd();
            c.args(["config", k, v]);
            run(c)?;
        }
        Ok(s)
    }

    /// Persistent blobless mirror of `branch` + all tags: every commit and tree, no file
    /// contents (laravel/framework: ~50 MB). Kept between jobs; blob packs fetched for
    /// counting are removed again by the caller.
    pub fn mirror(dir: &Path, url: &str, branch: &str) -> Result<Self> {
        if !dir.join("HEAD").exists() {
            if dir.exists() {
                std::fs::remove_dir_all(dir)?;
            }
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let mut c = git();
            c.args(["clone", "-q", "--bare", "--filter=blob:none", "--single-branch", "--no-tags", "--branch"])
                .arg(branch)
                .arg(url)
                .arg(dir);
            run(c)?;
        }
        let s = Scratch { dir: dir.to_path_buf(), keep: true };
        s.clean_interrupted()?;
        with_retry(|| {
            let mut c = s.cmd();
            c.args(["fetch", "-q", "--filter=blob:none", "--no-tags", "origin"])
                .arg(format!("+refs/heads/{branch}:refs/heads/{branch}"))
                .arg("+refs/tags/*:refs/tags/*");
            run(c)
        })?;
        Ok(s)
    }

    /// Commits along the first-parent chain, newest first.
    pub fn first_parent_commits(&self, branch: &str) -> Result<Vec<CommitLine>> {
        self.commit_lines(branch, "--first-parent")
    }

    /// Every non-merge commit reachable from the branch (including those merged in).
    pub fn non_merge_commits(&self, branch: &str) -> Result<Vec<CommitLine>> {
        self.commit_lines(branch, "--no-merges")
    }

    fn commit_lines(&self, branch: &str, mode: &str) -> Result<Vec<CommitLine>> {
        let mut c = self.cmd();
        c.args(["log", mode, "--format=%H %P %ct"]).arg(format!("refs/heads/{branch}"));
        let out = run(c)?;
        let mut v = Vec::new();
        for line in out.lines() {
            if let Some(c) = parse_commit_line(line)? {
                v.push(c);
            }
        }
        Ok(v)
    }

    /// AI tools that commits credit other than as author or co-author: by trailer, or by the line
    /// Claude Code adds to messages. Only since such tools exist, which keeps it quick.
    pub fn ai_marks(&self, branch: &str) -> Result<std::collections::HashMap<Oid, Vec<&'static str>>> {
        let log = |args: &[&str]| -> Result<String> {
            let mut c = self.cmd();
            c.args(["log", "--no-merges", "--since=2022-01-01"]).args(args).arg(format!("refs/heads/{branch}"));
            run(c)
        };
        let mut m: std::collections::HashMap<Oid, Vec<&'static str>> = Default::default();
        let out = log(&["--format=%H%x1f%(trailers:key=Assisted-by,key=Generated-by,key=AI-Assisted,key=Amp-Thread-ID,key=Claude-Session,unfold,separator=%x1e)"])?;
        for line in out.lines() {
            let Some((sha, trailers)) = line.split_once('\x1f') else { continue };
            for tool in trailers.split('\x1e').filter_map(ai_trailer) {
                m.entry(oid_from_hex(sha)?).or_default().push(tool);
            }
        }
        for sha in log(&["--format=%H", "--fixed-strings", "--grep=Generated with [Claude Code]"])?.lines() {
            m.entry(oid_from_hex(sha)?).or_default().push("claude");
        }
        Ok(m)
    }

    /// (commit, author name, author email, co-authors, title) for every commit of the branch, with the
    /// repository's .mailmap applied so one person with several names/emails becomes one.
    pub fn commit_authors(&self, branch: &str) -> Result<Vec<CommitAuthor>> {
        let r = format!("refs/heads/{branch}");
        // .mailmap is a blob and lazy fetching is disabled: fetch it explicitly
        let mut c = self.cmd();
        c.args(["rev-parse", "--verify", "-q"]).arg(format!("{r}:.mailmap"));
        let mailmap = run(c).ok().and_then(|s| oid_from_hex(s.trim()).ok());
        if let Some(m) = mailmap {
            if self.cat_file()?.get(&m)?.is_none() {
                self.fetch_blobs(&[m])?;
            }
        }
        let mut c = self.cmd();
        if mailmap.is_some() {
            c.args(["-c", &format!("mailmap.blob={r}:.mailmap")]);
        }
        c.args([
            "log", "--use-mailmap",
            "--format=%H%x1f%aN%x1f%aE%x1f%(trailers:key=Co-authored-by,valueonly,separator=%x1e)%x1f%s%x00",
        ])
        .arg(&r);
        let out = run(c)?;
        let mut v = Vec::new();
        for rec in out.split('\0') {
            let rec = rec.trim_start_matches('\n');
            let f: Vec<&str> = rec.splitn(5, '\x1f').collect();
            if f.len() < 3 {
                continue;
            }
            let coauthors = f
                .get(3)
                .map(|t| t.split('\x1e').filter_map(parse_person).collect())
                .unwrap_or_default();
            v.push(CommitAuthor {
                sha: oid_from_hex(f[0])?,
                name: clean_name(f[1]),
                email: f[2].trim().to_string(),
                coauthors,
                title: f.get(4).map(|t| t.trim().chars().take(200).collect()).unwrap_or_default(),
            });
        }
        Ok(v)
    }

    /// `git diff-tree --stdin` over many (new, base) pairs in one process; base None = root.
    /// Returns raw -z output. Callers must keep `new` unique within one call.
    pub fn diff_tree(&self, pairs: &[(Oid, Option<Oid>)]) -> Result<Vec<u8>> {
        self.diff_tree_with(&["-z", "--raw", "--no-abbrev"], pairs)
    }

    /// (path, added, removed) of every file changed by non-merge commits vs their parent, as
    /// `git log --numstat` counts them with Myers and without rename detection; binary files are
    /// 0, 0. Needs the blobs to be present.
    pub fn numstat(&self, commits: &[Oid]) -> Result<std::collections::HashMap<Oid, Vec<(String, i64, i64)>>> {
        let pairs: Vec<(Oid, Option<Oid>)> = commits.iter().map(|c| (*c, None)).collect();
        let out = self.diff_tree_with(&["-z", "--numstat", "--diff-algorithm=myers"], &pairs)?;
        // commits without any change are not listed at all
        let mut m: std::collections::HashMap<Oid, Vec<(String, i64, i64)>> = commits.iter().map(|c| (*c, Vec::new())).collect();
        let mut cur = None;
        for tok in out.split(|&b| b == 0) {
            let tok = tok.strip_prefix(b"\n").unwrap_or(tok);
            if tok.is_empty() {
                continue;
            }
            let mut f = tok.splitn(3, |&b| b == b'\t');
            match (f.next(), f.next(), f.next()) {
                (Some(sha), None, None) => cur = Some(oid_from_hex(std::str::from_utf8(sha)?)?),
                (Some(a), Some(r), Some(path)) => {
                    let n = |b: &[u8]| std::str::from_utf8(b).ok().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0); // "-" = binary
                    let c = cur.ok_or_else(|| anyhow!("numstat entry without commit"))?;
                    m.entry(c).or_default().push((String::from_utf8_lossy(path).into_owned(), n(a), n(r)));
                }
                _ => bail!("unexpected numstat output {:?}", String::from_utf8_lossy(tok)),
            }
        }
        Ok(m)
    }

    /// Non-merge commits of the branch with the author's own calendar day and the commit time.
    pub fn author_days(&self, branch: &str) -> Result<Vec<(Oid, chrono::NaiveDate, i64)>> {
        let mut c = self.cmd();
        c.args(["log", "--no-merges", "--date=format:%Y-%m-%d", "--format=%H %ad %ct"]).arg(format!("refs/heads/{branch}"));
        let out = run(c)?;
        out.lines()
            .map(|l| {
                let f: Vec<&str> = l.split(' ').collect();
                let [sha, day, ts] = f[..] else { bail!("unexpected log line {l:?}") };
                let ts: i64 = ts.parse()?;
                // a broken author date falls back to the commit's
                let day = day.parse().ok().or_else(|| chrono::DateTime::from_timestamp(ts, 0).map(|d| d.date_naive()));
                Ok((oid_from_hex(sha)?, day.ok_or_else(|| anyhow!("commit {sha} without a date"))?, ts))
            })
            .collect()
    }

    /// Like `diff_tree`, with renames (also of changed files). Needs the blobs.
    pub fn diff_tree_renames(&self, pairs: &[(Oid, Option<Oid>)]) -> Result<Vec<u8>> {
        self.diff_tree_with(&["-z", "--raw", "--no-abbrev", "-M", "-l2000"], pairs)
    }

    /// Every commit of the branch, oldest first, parents before children.
    pub fn all_commits(&self, branch: &str) -> Result<Vec<crate::life::Commit>> {
        let mut c = self.cmd();
        c.args(["log", "--reverse", "--topo-order", "--format=%H %ct %P"]).arg(format!("refs/heads/{branch}"));
        let out = run(c)?;
        let mut index: std::collections::HashMap<Oid, usize> = Default::default();
        let mut v = Vec::new();
        for line in out.lines() {
            let mut f = line.split(' ').filter(|s| !s.is_empty());
            let sha = oid_from_hex(f.next().ok_or_else(|| anyhow!("empty log line"))?)?;
            let time = f.next().ok_or_else(|| anyhow!("log line without time"))?.parse()?;
            let parents = f
                .map(|p| index.get(&oid_from_hex(p)?).copied().ok_or_else(|| anyhow!("parent {p} comes after its child")))
                .collect::<Result<_>>()?;
            index.insert(sha, v.len());
            v.push(crate::life::Commit { sha, time, parents });
        }
        Ok(v)
    }

    /// The commit that wrote each line of a file at the head of the branch, says git.
    pub fn blame(&self, branch: &str, path: &str) -> Result<Vec<Oid>> {
        let mut c = self.cmd();
        c.args(["-c", "diff.algorithm=histogram", "blame", "--porcelain"]).arg(format!("refs/heads/{branch}")).arg("--").arg(path);
        let out = run(c)?;
        out.lines()
            .filter(|l| {
                let mut f = l.split(' ');
                f.next().is_some_and(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    && f.next().is_some_and(|n| n.parse::<u32>().is_ok())
            })
            .map(|l| oid_from_hex(&l[..40]))
            .collect()
    }

    /// An existing repository, left alone afterwards.
    pub fn open(dir: &Path) -> Self {
        Scratch { dir: dir.to_path_buf(), keep: true }
    }

    /// Number of commits reachable from the branch, merges included.
    pub fn head_of(&self, branch: &str) -> Result<Option<Oid>> {
        let mut c = self.cmd();
        c.args(["rev-parse", "--verify", "-q"]).arg(format!("refs/heads/{branch}^{{commit}}"));
        Ok(run(c).ok().and_then(|s| oid_from_hex(s.trim()).ok()))
    }

    /// (path, blob) of every regular file at the head of the branch.
    pub fn files_at(&self, branch: &str) -> Result<Vec<(String, Oid)>> {
        let mut c = self.cmd();
        c.args(["ls-tree", "-r", "-z", "--full-tree"]).arg(format!("refs/heads/{branch}"));
        let out = run(c)?;
        let mut v = Vec::new();
        for rec in out.split('\0').filter(|r| r.starts_with("100")) {
            let (meta, path) = rec.split_once('\t').ok_or_else(|| anyhow!("unexpected ls-tree output"))?;
            let sha = meta.split(' ').nth(2).ok_or_else(|| anyhow!("ls-tree entry without id"))?;
            v.push((path.to_string(), oid_from_hex(sha)?));
        }
        Ok(v)
    }

    pub fn commit_count(&self, branch: &str) -> Result<u64> {
        let mut c = self.cmd();
        c.args(["rev-list", "--count"]).arg(format!("refs/heads/{branch}"));
        Ok(run(c)?.trim().parse()?)
    }

    fn diff_tree_with(&self, args: &[&str], pairs: &[(Oid, Option<Oid>)]) -> Result<Vec<u8>> {
        let mut c = self.cmd();
        c.args(["diff-tree", "--stdin", "-r", "--no-renames", "--root"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn()?;
        let mut input = String::with_capacity(pairs.len() * 82);
        for (new, base) in pairs {
            input.push_str(&hex(new));
            if let Some(b) = base {
                input.push(' ');
                input.push_str(&hex(b));
            }
            input.push('\n');
        }
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
        let out = child.wait_with_output()?;
        writer.join().map_err(|_| anyhow!("stdin writer panicked"))??;
        if !out.status.success() {
            bail!("diff-tree failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(out.stdout)
    }

    fn cmd(&self) -> Command {
        let mut c = git();
        c.arg("-C").arg(&self.dir);
        c
    }

    /// Fetch commit + every tree of `rev` (branch, tag or sha), no blobs. Returns the commit sha.
    pub fn fetch_snapshot(&self, rev: &str) -> Result<Oid> {
        with_retry(|| {
            let mut c = self.cmd();
            c.args(["fetch", "-q", "--depth=1", "--filter=blob:none", "--no-tags", "origin"]).arg(rev);
            run(c)
        })?;
        let mut c = self.cmd();
        c.args(["rev-parse", "FETCH_HEAD^{commit}"]);
        oid_from_hex(&run(c)?)
    }

    /// Fetch commit + trees of several revisions in ONE request (trees shared between
    /// them travel once). Revisions that are full shas are used as-is; names (tags,
    /// branches) are fetched one by one so FETCH_HEAD can resolve them.
    /// If the combined fetch fails (e.g. one sha vanished upstream), falls back to
    /// one fetch per revision so a single bad snapshot cannot sink the batch.
    pub fn fetch_snapshots(&self, revs: &[String]) -> Result<Vec<Result<Oid>>> {
        let all_shas = revs.iter().all(|r| r.len() == 40 && r.bytes().all(|b| b.is_ascii_hexdigit()));
        if revs.len() > 1 && all_shas {
            let fetched = with_retry(|| {
                let mut c = self.cmd();
                c.args(["fetch", "-q", "--depth=1", "--filter=blob:none", "--no-tags", "origin"]).args(revs);
                run(c)
            });
            if fetched.is_ok() {
                return Ok(revs.iter().map(|r| oid_from_hex(r)).collect());
            }
        }
        Ok(revs.iter().map(|r| self.fetch_snapshot(r)).collect())
    }

    /// Fetch exactly these blobs in one request (same mechanism git uses for lazy fetch,
    /// but batched).
    pub fn fetch_blobs(&self, oids: &[Oid]) -> Result<()> {
        if oids.is_empty() {
            return Ok(());
        }
        with_retry(|| self.fetch_blobs_once(oids))
    }

    fn fetch_blobs_once(&self, oids: &[Oid]) -> Result<()> {
        let mut c = self.cmd();
        c.env("GIT_HTTP_LOW_SPEED_TIME", STALL_SECS);
        c.args([
            "-c", "fetch.negotiationAlgorithm=noop",
            // always keep the batch as one pack (never explode into loose objects),
            // so it can be deleted as a unit after counting
            "-c", "fetch.unpackLimit=1", "-c", "transfer.unpackLimit=1",
            "fetch", "-q", "origin", "--no-tags", "--no-write-fetch-head",
            "--recurse-submodules=no", "--filter=blob:none", "--stdin",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
        let mut child = c.spawn()?;
        {
            let mut stdin = child.stdin.take().unwrap();
            let mut buf = String::with_capacity(oids.len() * 41);
            for o in oids {
                buf.push_str(&hex(o));
                buf.push('\n');
            }
            // when git has already given up this is a broken pipe; its own message says why
            let _ = stdin.write_all(buf.as_bytes());
        }
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!("blob fetch failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(())
    }

    pub fn pack_files(&self) -> std::collections::HashSet<PathBuf> {
        std::fs::read_dir(self.dir.join("objects/pack"))
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    /// Delete packs written after `before` (the blob batches we already counted).
    pub fn remove_new_packs(&self, before: &std::collections::HashSet<PathBuf>) -> Result<()> {
        for p in self.pack_files() {
            if !before.contains(&p) {
                std::fs::remove_file(&p)?;
            }
        }
        Ok(())
    }

    /// Start a round of temporary blob packs: everything fetched until the guard is dropped is
    /// deleted again, also when the round fails. A marker with the packs to keep is left on disk
    /// meanwhile, so `clean_interrupted` can finish the job after a crash or power cut.
    pub fn temp_packs(&self) -> Result<TempPacks<'_>> {
        let before = self.pack_files();
        let mut text = String::new();
        for p in &before {
            text.push_str(&p.file_name().unwrap_or_default().to_string_lossy());
            text.push('\n');
        }
        text.push_str(ROUND_END);
        // synced and renamed: a half-written list would make us delete packs we need
        let tmp = self.dir.join("histoloc-blob-round.tmp");
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, self.dir.join(ROUND_MARKER))?;
        Ok(TempPacks { repo: self, before })
    }

    /// Delete what a killed process left behind: blob packs of an unfinished round and
    /// half-received packs. Only call while nothing else uses this repository.
    fn clean_interrupted(&self) -> Result<()> {
        let marker = self.dir.join(ROUND_MARKER);
        if let Ok(text) = std::fs::read_to_string(&marker) {
            if let Some(list) = text.strip_suffix(ROUND_END) {
                let keep = list.lines().map(|n| self.dir.join("objects/pack").join(n)).collect();
                self.remove_new_packs(&keep)?;
            }
            std::fs::remove_file(&marker)?;
        }
        for p in self.pack_files() {
            if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("tmp_")) {
                std::fs::remove_file(&p)?;
            }
        }
        Ok(())
    }

    pub fn cat_file(&self) -> Result<CatFile> {
        CatFile::spawn(&self.dir)
    }

    pub fn disk_bytes(&self) -> u64 {
        dir_size(&self.dir)
    }
}

const ROUND_MARKER: &str = "histoloc-blob-round";
const ROUND_END: &str = "-- end --\n";

/// See `Scratch::temp_packs`. Drop every `CatFile` first: an open one keeps the disk space of
/// deleted packs in use.
pub struct TempPacks<'a> {
    repo: &'a Scratch,
    before: std::collections::HashSet<PathBuf>,
}

impl Drop for TempPacks<'_> {
    fn drop(&mut self) {
        match self.repo.remove_new_packs(&self.before) {
            Ok(()) => {
                let _ = std::fs::remove_file(self.repo.dir.join(ROUND_MARKER));
            }
            // the marker stays, so the next job tries again
            Err(e) => eprintln!("could not delete temporary packs: {e:#}"),
        }
    }
}

/// Free bytes on the filesystem holding `dir`.
pub fn free_bytes(dir: &Path) -> Result<u64> {
    let mut c = Command::new("df");
    c.arg("-Pk").arg(dir);
    let out = run(c)?;
    out.lines()
        .last()
        .and_then(|l| l.split_whitespace().nth(3))
        .and_then(|kb| kb.parse::<u64>().ok())
        .map(|kb| kb * 1024)
        .ok_or_else(|| anyhow!("unexpected df output: {out}"))
}

/// Does the remote answer? Tells a broken connection from a broken commit.
pub fn reachable(url: &str) -> bool {
    run_net(|| {
        let mut c = git();
        c.args(["ls-remote", url, "HEAD"]);
        c
    })
    .is_ok()
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

pub fn dir_size(p: &Path) -> u64 {
    let mut total = 0;
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            match e.metadata() {
                Ok(m) if m.is_dir() => total += dir_size(&e.path()),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total
}

/// Long-lived `git cat-file --batch`.
pub struct CatFile {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

pub struct Object {
    pub kind: String,
    pub data: Vec<u8>,
}

impl CatFile {
    fn spawn(dir: &Path) -> Result<Self> {
        let mut c = git();
        c.arg("-C").arg(dir).args(["cat-file", "--batch"]);
        c.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = c.spawn()?;
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::with_capacity(1 << 20, child.stdout.take().unwrap());
        Ok(CatFile { child, stdin, stdout })
    }

    /// Returns None when the object is not present locally.
    pub fn get(&mut self, oid: &Oid) -> Result<Option<Object>> {
        writeln!(self.stdin, "{}", hex(oid))?;
        self.stdin.flush()?;
        let mut header = String::new();
        self.stdout.read_line(&mut header)?;
        let parts: Vec<&str> = header.trim_end().split(' ').collect();
        if parts.len() == 2 && parts[1] == "missing" {
            return Ok(None);
        }
        if parts.len() != 3 {
            bail!("unexpected cat-file header {header:?}");
        }
        let size: usize = parts[2].parse()?;
        let mut data = vec![0u8; size + 1]; // + trailing LF
        self.stdout.read_exact(&mut data)?;
        data.truncate(size);
        Ok(Some(Object { kind: parts[1].to_string(), data }))
    }

    pub fn must(&mut self, oid: &Oid) -> Result<Object> {
        self.get(oid)?.ok_or_else(|| anyhow!("object {} missing", hex(oid)))
    }
}

impl Drop for CatFile {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EntryKind {
    Blob,
    Tree,
    Link,      // symbolic link: git counts the path it points to as a line
    Submodule, // git counts "Subproject commit <sha>" as a line
    Other,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    pub oid: Oid,
}

pub fn parse_tree(data: &[u8]) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let sp = data[i..].iter().position(|&b| b == b' ').ok_or_else(|| anyhow!("bad tree"))? + i;
        let mode = &data[i..sp];
        let nul = data[sp..].iter().position(|&b| b == 0).ok_or_else(|| anyhow!("bad tree"))? + sp;
        let name = String::from_utf8_lossy(&data[sp + 1..nul]).into_owned();
        let oid: Oid = data
            .get(nul + 1..nul + 21)
            .ok_or_else(|| anyhow!("truncated tree"))?
            .try_into()?;
        let kind = match mode {
            b"40000" | b"040000" => EntryKind::Tree,
            b"100644" | b"100755" | b"100664" => EntryKind::Blob,
            b"120000" => EntryKind::Link,
            b"160000" => EntryKind::Submodule,
            _ => EntryKind::Other,
        };
        out.push(Entry { name, kind, oid });
        i = nul + 21;
    }
    Ok(out)
}

pub struct CommitInfo {
    pub tree: Oid,
    pub committed_at: i64,
}

pub fn parse_commit(data: &[u8]) -> Result<CommitInfo> {
    let text = String::from_utf8_lossy(data);
    let mut tree = None;
    let mut ts = 0;
    for line in text.lines() {
        if line.is_empty() {
            break;
        }
        if let Some(t) = line.strip_prefix("tree ") {
            tree = Some(oid_from_hex(t)?);
        } else if let Some(c) = line.strip_prefix("committer ") {
            // "... <email> 1700000000 +0100"
            let mut it = c.rsplitn(3, ' ');
            let _tz = it.next();
            ts = it.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        }
    }
    Ok(CommitInfo { tree: tree.ok_or_else(|| anyhow!("commit without tree"))?, committed_at: ts })
}

/// Commit-only (treeless) mirror of one branch, kept on disk for daily sampling.
/// Small: commits only, no trees, no blobs.
pub fn update_meta_repo(dir: &Path, url: &str, branch: &str) -> Result<()> {
    if !dir.join("HEAD").exists() {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut c = git();
        c.args(["clone", "-q", "--bare", "--filter=tree:0", "--single-branch", "--no-tags", "--branch"])
            .arg(branch)
            .arg(url)
            .arg(dir);
        run(c)?;
    } else {
        let mut c = git();
        c.arg("-C").arg(dir).args(["fetch", "-q", "--no-tags", "origin"])
            .arg(format!("+refs/heads/{branch}:refs/heads/{branch}"));
        run(c)?;
    }
    Ok(())
}

/// (sha, unix commit time) on the first-parent chain, newest first.
pub fn first_parent_log(dir: &Path, branch: &str) -> Result<Vec<(Oid, i64)>> {
    let mut c = git();
    c.arg("-C").arg(dir).args(["log", "--first-parent", "--format=%H %ct"]).arg(branch);
    let out = run(c)?;
    let mut v = Vec::new();
    for line in out.lines() {
        if let Some((h, t)) = line.split_once(' ') {
            v.push((oid_from_hex(h)?, t.parse().unwrap_or(0)));
        }
    }
    Ok(v)
}

pub struct CommitAuthor {
    pub sha: Oid,
    pub name: String,
    pub email: String,
    pub coauthors: Vec<(String, String)>,
    /// first line of the message, at most 200 characters
    pub title: String,
}

/// "Jane Doe <jane@example.com>" -> (name, email)
pub fn parse_person(s: &str) -> Option<(String, String)> {
    let s = s.trim();
    let (name, rest) = s.split_once('<')?;
    let email = rest.split_once('>')?.0.trim();
    if email.is_empty() {
        return None;
    }
    Some((clean_name(name), email.to_string()))
}

/// A name as it should be shown: a mistyped command can leave "--author=" in it, as in Bitcoin's
/// "--author=Satoshi Nakamoto" (2010).
pub fn clean_name(name: &str) -> String {
    let n = name.trim();
    let n = n.strip_prefix("--author=").unwrap_or(n);
    n.trim_matches(|c: char| c == '"' || c == '\'' || c.is_whitespace()).to_string()
}

/// Automation accounts; hidden from contributor rankings by default.
pub fn is_bot(name: &str, email: &str) -> bool {
    let (n, e) = (name.trim().to_lowercase(), email.trim().to_lowercase());
    let local = e.split('@').next().unwrap_or("");
    // "...-autoroll", "skia-deps-roller", "chrome-release-bot"; the hyphen keeps people called
    // Roller or Talbot out
    let machine = |s: &str| s.contains("autoroll") || s.contains("-roller") || s.ends_with("-bot") || s.contains("-bot@") || s.ends_with("+robot");
    n.contains("[bot]")
        || e.contains("[bot]")
        || n.ends_with(" bot")
        || n.contains(" bot (")
        || n.contains("(robot)")
        || n == "bot"
        || n.starts_with("bot (") // WordPress: "Bot (Assets)", "Bot (Translations)"
        || ["bumpbot", "potbot"].contains(&n.as_str()) // WordPress: version bumps, translation templates
        || ["bors", "rustbot"].contains(&n.as_str()) // Rust: merge queue, submodule updates
        || n.ends_with(" robot") // Go: "Gopher Robot"
        || ["merge-script", "drahtbot"].contains(&n.as_str()) // Bitcoin: the maintainers' merge script, CI bot
        || machine(&n)
        || machine(local)
        || e.contains("gserviceaccount.com") // Google Cloud service accounts are never people
        || (local.starts_with("mdb.") && e.ends_with("@google.com")) // Google group used by release jobs
        || ["commit-queue", "chrome-admin", "chrome-release"].contains(&local)
        || ["dependabot", "github-actions", "renovate", "styleci", "greenkeeper", "imgbot", "snyk-bot", "allcontributors", "semantic-release"]
            .iter()
            .any(|b| n.contains(b) || e.contains(b))
}

pub struct CommitLine {
    pub sha: Oid,
    pub parent: Option<Oid>, // first parent
    pub parents: usize,
    pub ts: i64,
}

/// The AI coding tool behind an author or co-author, None for people and for other automation.
/// Goes by the address the tool itself commits with. A name alone is never enough: Claude is a
/// first name, and people work at openai.com.
pub fn ai_tool(name: &str, email: &str) -> Option<&'static str> {
    let (n, e) = (name.trim().to_lowercase(), email.trim().to_lowercase());
    let (local, domain) = e.rsplit_once('@').unwrap_or((e.as_str(), ""));
    let account = if domain == "users.noreply.github.com" { local.rsplit('+').next().unwrap_or("") } else { "" };
    let app = n.strip_suffix("[bot]").or_else(|| account.strip_suffix("[bot]")).unwrap_or("");
    let no_person = local == "noreply" || local == "no-reply" || local == "bot" || local.ends_with("agent");
    Some(match (local, domain) {
        (_, "anthropic.com") if no_person => "claude",
        ("amp", "ampcode.com") => "amp",
        (_, "ampcode.com") if no_person => "amp",
        ("cursoragent", _) => "cursor",
        (_, "cursor.com" | "cursor.sh") if no_person => "cursor",
        ("codex", "openai.com") => "codex",
        (_, "openai.com") if no_person => "codex",
        (_, "all-hands.dev" | "openhands.dev") => "openhands",
        (_, "aider.chat") => "aider",
        (_, "factory.ai") if no_person || local.contains("droid") => "droid",
        (_, "google.com") if no_person && n.starts_with("gemini") => "gemini",
        (l, "google.com") if l.starts_with("corpagent-") => "google-agent",
        _ if account == "copilot" || app == "copilot-swe-agent" || app == "github-copilot" || app == "copilot" => "copilot",
        _ if account == "claude" || app == "claude" || app == "claude-code" => "claude",
        _ if app == "cursor" || app == "cursoragent" => "cursor",
        _ if app.contains("codex") => "codex",
        _ if app.starts_with("devin-ai") => "devin",
        _ if app.contains("jules") => "jules",
        _ if app.starts_with("gemini") => "gemini",
        _ if app.contains("openhands") => "openhands",
        _ if app.contains("droid") => "droid",
        _ if app.starts_with("sweep-ai") || app == "sweep-nightly" => "sweep",
        _ if n.ends_with("(aider)") => "aider",
        _ if n.starts_with("ai (") && no_person => ai_in_text(&n),
        _ => return None,
    })
}

/// The tool named in free text such as "Claude Opus 5.5 (Medium)"; "other" when none is known.
pub fn ai_in_text(text: &str) -> &'static str {
    let t = text.to_lowercase();
    let word = |w: &str| t.split(|c: char| !c.is_alphanumeric()).any(|x| x == w);
    for (tool, words) in [
        ("claude", &["claude", "anthropic"][..]),
        ("copilot", &["copilot"]),
        ("cursor", &["cursor"]),
        ("codex", &["codex", "chatgpt", "gpt", "openai"]),
        ("gemini", &["gemini"]),
        ("amp", &["amp", "ampcode"]),
        ("devin", &["devin"]),
        ("jules", &["jules"]),
        ("openhands", &["openhands"]),
        ("aider", &["aider"]),
    ] {
        if words.iter().any(|w| word(w)) {
            return tool;
        }
    }
    "other"
}

/// The tool a commit trailer gives credit to (Assisted-by: Gemini, Ai-Assisted: true, ...).
fn ai_trailer(line: &str) -> Option<&'static str> {
    let (key, value) = line.split_once(':')?;
    let value = value.trim();
    match key.trim().to_lowercase().as_str() {
        "amp-thread-id" => Some("amp"),
        "claude-session" => Some("claude"),
        "assisted-by" | "generated-by" | "ai-assisted" => {
            let v = value.to_lowercase();
            let says_no = v.is_empty() || ["no", "none", "false", "n/a", "0"].contains(&v.as_str());
            // "Assisted-by: Jane Doe <jane@example.com>" thanks a person
            let person = value.contains('@') && ai_in_text(value) == "other";
            (!says_no && !person).then(|| ai_in_text(value))
        }
        _ => None,
    }
}

pub fn is_ai(name: &str, email: &str) -> bool {
    ai_tool(name, email).is_some()
}

/// "<sha> <parents...> <unix time>"; a root commit has no parent ("<sha>  <time>").
pub fn parse_commit_line(line: &str) -> Result<Option<CommitLine>> {
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(None);
    }
    let ts = parts[parts.len() - 1].parse().unwrap_or(0);
    let parent = if parts.len() >= 3 { Some(oid_from_hex(parts[1])?) } else { None };
    Ok(Some(CommitLine { sha: oid_from_hex(parts[0])?, parent, parents: parts.len() - 2, ts }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numstat_counts_like_git_log() {
        let dir = std::env::temp_dir().join(format!("histoloc-numstat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let g = |args: &[&str], date: &str| {
            let o = Command::new("git").arg("-C").arg(&dir)
                .args(["-c", "user.name=A", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false"]).args(args)
                .env("GIT_AUTHOR_DATE", date).env("GIT_COMMITTER_DATE", "2026-11-14T16:00:00+00:00")
                .env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
            assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        };
        let put = |n: &str, s: &str| std::fs::write(dir.join(n), s).unwrap();
        // Sunday in Japan while it is still Saturday in UTC
        let d = "2026-11-15T01:00:00+09:00";
        g(&["init", "-q", "-b", "main"], d);
        put("a.rs", "1\n2\n3\n");
        put("data.unknownext", "x\ny\n");
        put("bin", "\0\0");
        g(&["add", "-A"], d);
        g(&["commit", "-qm", "root"], d);
        g(&["mv", "a.rs", "b.rs"], d);
        g(&["commit", "-qm", "move"], d);
        g(&["commit", "-q", "--allow-empty", "-m", "empty"], d);

        let s = Scratch { dir: dir.clone(), keep: false };
        let days = s.author_days("main").unwrap();
        assert!(days.iter().all(|c| c.1.to_string() == "2026-11-15"));
        assert_eq!(s.commit_count("main").unwrap(), 3);
        let shas: Vec<Oid> = days.iter().map(|c| c.0).collect();
        let m = s.numstat(&shas).unwrap();
        // newest first: empty, a move is removed + added, unknown languages count, binaries do not
        let sums: Vec<_> = shas.iter().map(|c| m[c].iter().fold((0, 0), |t, f| (t.0 + f.1, t.1 + f.2))).collect();
        assert_eq!(sums, [(0, 0), (3, 3), (5, 0)]);
        assert_eq!(m[&shas[1]], [("a.rs".to_string(), 0, 3), ("b.rs".to_string(), 3, 0)]);
        assert_eq!(m[&shas[2]].len(), 3);
    }

    #[test]
    fn only_transient_errors_are_retried() {
        let mut n = 0;
        let r = with_retry(|| {
            n += 1;
            if n == 1 { bail!("fatal: unable to access 'x': Operation too slow.") }
            Ok(n)
        });
        assert_eq!(r.unwrap(), 2);
        let mut n = 0;
        let r: Result<()> = with_retry(|| {
            n += 1;
            bail!("remote: Repository not found.")
        });
        assert!(r.is_err() && n == 1);
    }

    #[test]
    fn temporary_packs_never_outlive_their_round() {
        let dir = std::env::temp_dir().join(format!("histoloc-packs-{}", std::process::id()));
        let packs = dir.join("objects/pack");
        std::fs::create_dir_all(&packs).unwrap();
        let s = Scratch { dir: dir.clone(), keep: false }; // removes the directory at the end
        let put = |n: &str| std::fs::write(packs.join(n), b"x").unwrap();
        let names = || {
            let mut v: Vec<String> =
                s.pack_files().iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        put("pack-trees.pack");

        // a round that ends early, as `?` does
        let round = s.temp_packs().unwrap();
        put("pack-blobs.pack");
        drop(round);
        assert_eq!(names(), ["pack-trees.pack"]);
        assert!(!dir.join(ROUND_MARKER).exists());

        // a killed process: no destructor runs
        std::mem::forget(s.temp_packs().unwrap());
        put("pack-blobs.pack");
        put("tmp_pack_abc");
        s.clean_interrupted().unwrap();
        assert_eq!(names(), ["pack-trees.pack"]);

        // packs fetched outside a round are kept, and a damaged marker deletes nothing
        put("pack-more-trees.pack");
        s.clean_interrupted().unwrap();
        std::fs::write(dir.join(ROUND_MARKER), "").unwrap();
        s.clean_interrupted().unwrap();
        assert_eq!(names(), ["pack-more-trees.pack", "pack-trees.pack"]);

        assert!(free_bytes(&dir).unwrap() > 0);
    }

    #[test]
    fn people_and_bots() {
        assert_eq!(parse_person(" Taylor Otwell <taylor@laravel.com> "), Some(("Taylor Otwell".into(), "taylor@laravel.com".into())));
        assert_eq!(parse_person("no email"), None);
        assert!(is_bot("dependabot[bot]", "49699333+dependabot[bot]@users.noreply.github.com"));
        assert!(is_bot("StyleCI Bot", "bot@styleci.io"));
        assert!(is_bot("Bot (Assets)", "nobody@localhost"));
        assert!(is_bot("potbot", "potbot@1a063a9b-81f0-0310-95a4-ce76da25c4cd"));
        assert!(is_bot("bors", "bors@rust-lang.org"));
        assert!(is_bot("Gopher Robot", "gobot@golang.org"));
        assert!(!is_bot("Thomas Symborski", "symborski@example.com"));
        assert!(!is_bot("Taylor Otwell", "taylorotwell@gmail.com"));
        assert!(!is_bot("Abbott", "abbott@example.com"));
        for (n, e) in [
            ("chromium-autoroll", "chromium-autoroll@skia-public.iam.gserviceaccount.com"),
            ("Findit", "findit-for-me@appspot.gserviceaccount.com"),
            ("v8-autoroll", "v8-autoroll@chromium.org"),
            ("skia-deps-roller@chromium.org", "skia-deps-roller@chromium.org"),
            ("Chromium WPT Sync", "blink-w3c-test-autoroller@chromium.org"),
            ("Rebaseline Bot", "blink-rebaseline-bot@chromium.org"),
            ("Chrome Release Bot (LUCI)", "x@example.com"),
            ("Chrome Metrics Logs", "chrome-metrics-team+robot@google.com"),
            ("Chrome Release Translations", "mdb.chrome-release-translation-dump@google.com"),
            ("chrome-release@google.com", "chrome-release@google.com@0039d316-1c4b-4281-b951-d872f2087c98"),
            ("commit-queue@webkit.org", "commit-queue@webkit.org@bbb929c8-8fbe-4397-9dbb-9b2b20218538"),
        ] {
            assert!(is_bot(n, e), "{n} <{e}>");
        }
        for (n, e) in [
            ("Alexandre Courbot", "acourbot@chromium.org"),
            ("Andreu Botella", "abotella@igalia.com"),
            ("Matt Roller", "roller@example.com"),
            ("Googler", "noreply@google.com"), // a person whose name was removed
            ("Maksim Sadym", "69349599+sadym-chromium@users.noreply.github.com"),
        ] {
            assert!(!is_bot(n, e), "{n} <{e}>");
        }
for (n, e, tool) in [
            ("Amp", "amp@ampcode.com", "amp"),
            ("Claude Opus 5.5", "noreply@anthropic.com", "claude"),
            ("claude[bot]", "209825114+claude[bot]@users.noreply.github.com", "claude"),
            ("Copilot", "198982749+Copilot@users.noreply.github.com", "copilot"),
            ("copilot-swe-agent[bot]", "198982749+Copilot@users.noreply.github.com", "copilot"),
            ("Cursor", "cursoragent@cursor.com", "cursor"),
            ("Gemini", "noreply@google.com", "gemini"),
            ("corpagent-eng-x (Agent)", "corpagent-eng-x@google.com", "google-agent"),
            ("AI (Claude Opus 4.7 via Pi)", "noreply@pi.dev", "claude"),
            ("devin-ai-integration[bot]", "158243242+devin-ai-integration[bot]@users.noreply.github.com", "devin"),
            ("Paul Gauthier (aider)", "paul@example.com", "aider"),
        ] {
            assert_eq!(ai_tool(n, e), Some(tool), "{n} <{e}>");
        }
        for (n, e) in [
            ("Taylor Otwell", "taylor@laravel.com"),
            ("Ampère Dupont", "ampere@example.com"),
            ("Claude van der Merwe", "cvandermerwe@google.com"),
            ("Claude", "claude@example.fr"),
            ("Brett Wilson", "brettw@openai.com"),
            ("Googler", "noreply@google.com"),
            ("Devin Rousso", "devinrousso@microsoft.com"),
            ("dependabot[bot]", "49699333+dependabot[bot]@users.noreply.github.com"),
        ] {
            assert_eq!(ai_tool(n, e), None, "{n} <{e}>");
        }
        for (line, tool) in [
            ("Assisted-by: Gemini", Some("gemini")),
            ("Assisted-by: Claude Opus 5.5 (Medium)", Some("claude")),
            ("Ai-Assisted: true", Some("other")),
            ("AI-assisted: no", None),
            ("Assisted-by: Jane Doe <jane@example.com>", None),
            ("Amp-Thread-ID: https://ampcode.com/threads/T-1", Some("amp")),
            ("Reviewed-by: Claude <c@example.com>", None),
        ] {
            assert_eq!(ai_trailer(line), tool, "{line}");
        }
    }

    #[test]
    fn names_without_command_leftovers() {
        assert_eq!(super::clean_name("--author=Satoshi Nakamoto"), "Satoshi Nakamoto");
        assert_eq!(super::clean_name(" --author=\"A B\" "), "A B");
        assert_eq!(super::clean_name("Ada Lovelace"), "Ada Lovelace");
    }

    #[test]
    fn commit_lines_with_and_without_parents() {
        let a = "1111111111111111111111111111111111111111";
        let b = "2222222222222222222222222222222222222222";
        let c = "3333333333333333333333333333333333333333";
        let l = parse_commit_line(&format!("{a}  1700000000")).unwrap().unwrap();
        assert_eq!((l.parent, l.parents, l.ts), (None, 0, 1700000000));
        let l = parse_commit_line(&format!("{a} {b} 1700000000")).unwrap().unwrap();
        assert_eq!((l.parent, l.parents), (Some(oid_from_hex(b).unwrap()), 1));
        let l = parse_commit_line(&format!("{a} {b} {c} 1700000000")).unwrap().unwrap(); // merge
        assert_eq!((l.parent, l.parents), (Some(oid_from_hex(b).unwrap()), 2));
    }
}
