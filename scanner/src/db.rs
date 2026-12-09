//! Postgres-backed memo and job queue.

use crate::classify::{Agg, BlobCounts, Counts};
use crate::git::Oid;
use crate::scan::{BlobRow, Memo};
use anyhow::Result;
use postgres::{Client, NoTls};
use serde_json::Value;
use std::collections::HashMap;

pub fn connect(url: &str) -> Result<Client> {
    Ok(Client::connect(url, NoTls)?)
}

pub struct PgMemo<'a> {
    pub c: &'a mut Client,
    /// version of the memo rows: 1 for line rules 1, lines::MEMO_VER for rules 2
    pub ver: i32,
}

fn oid(v: &[u8]) -> Oid {
    v.try_into().unwrap_or([0; 20])
}

// The memo tables are shared by all workers. Every INSERT below is ordered by primary key so
// that two workers saving overlapping rows wait for each other instead of deadlocking.
impl Memo for PgMemo<'_> {
    fn known_trees(&mut self, oids: &[Oid]) -> Result<HashMap<Oid, Agg>> {
        let shas: Vec<&[u8]> = oids.iter().map(|o| o.as_slice()).collect();
        let rows = self.c.query(
            "SELECT sha, stats FROM tree_stats WHERE ver = $1 AND sha = ANY($2)",
            &[&self.ver, &shas],
        )?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let sha: Vec<u8> = r.get(0);
                let stats: Value = r.get(1);
                (oid(&sha), Agg::from_json(&stats))
            })
            .collect())
    }

    fn known_blobs(&mut self, keys: &[(Oid, String)]) -> Result<BlobCounts<Oid>> {
        let shas: Vec<&[u8]> = keys.iter().map(|k| k.0.as_slice()).collect();
        let langs: Vec<&str> = keys.iter().map(|k| k.1.as_str()).collect();
        let rows = self.c.query(
            "SELECT b.sha, b.language, b.code, b.comment, b.blank, b.text, COALESCE(b.detected, b.language)
               FROM unnest($1::bytea[], $2::text[]) AS q(sha, language)
               JOIN blob_stats b ON b.sha = q.sha AND b.language = q.language AND b.ver = $3",
            &[&shas, &langs, &self.ver],
        )?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let sha: Vec<u8> = r.get(0);
                (
                    (oid(&sha), r.get::<_, String>(1)),
                    (r.get(6), Counts { files: 1, code: r.get(2), comment: r.get(3), blank: r.get(4), text: r.get(5) }),
                )
            })
            .collect())
    }

    fn put_blobs(&mut self, rows: &[BlobRow]) -> Result<()> {
        for chunk in rows.chunks(5000) {
            let shas: Vec<&[u8]> = chunk.iter().map(|r| r.oid.as_slice()).collect();
            let langs: Vec<&str> = chunk.iter().map(|r| r.lang.as_str()).collect();
            let code: Vec<i64> = chunk.iter().map(|r| r.counts.code).collect();
            let comment: Vec<i64> = chunk.iter().map(|r| r.counts.comment).collect();
            let blank: Vec<i64> = chunk.iter().map(|r| r.counts.blank).collect();
            let bytes: Vec<i64> = chunk.iter().map(|r| r.bytes).collect();
            let text: Vec<i64> = chunk.iter().map(|r| r.counts.text).collect();
            // the language is kept only where the key does not already say it
            let detected: Vec<Option<&str>> = chunk.iter().map(|r| Some(r.detected.as_str()).filter(|d| *d != r.lang)).collect();
            self.c.execute(
                "INSERT INTO blob_stats (sha, language, ver, code, comment, blank, bytes, text, detected)
                 SELECT s, l, $7, c, cm, b, by, t, d
                   FROM unnest($1::bytea[], $2::text[], $3::int8[], $4::int8[], $5::int8[], $6::int8[], $8::int8[], $9::text[])
                        AS t(s, l, c, cm, b, by, t, d)
                  ORDER BY s, l
                 ON CONFLICT DO NOTHING",
                &[&shas, &langs, &code, &comment, &blank, &bytes, &self.ver, &text, &detected],
            )?;
        }
        Ok(())
    }

    fn put_trees(&mut self, rows: &[(Oid, Agg)]) -> Result<()> {
        let shas: Vec<&[u8]> = rows.iter().map(|r| r.0.as_slice()).collect();
        let stats: Vec<Value> = rows.iter().map(|r| r.1.to_json()).collect();
        self.c.execute(
            "INSERT INTO tree_stats (sha, ver, stats)
             SELECT s, $3, j FROM unnest($1::bytea[], $2::jsonb[]) AS t(s, j)
              ORDER BY s
             ON CONFLICT DO NOTHING",
            &[&shas, &stats, &self.ver],
        )?;
        Ok(())
    }
}

impl crate::churn::DiffMemo for PgMemo<'_> {
    fn known_diffs(&mut self, keys: &[(Oid, Oid)]) -> Result<HashMap<(Oid, Oid), (i64, i64)>> {
        let olds: Vec<&[u8]> = keys.iter().map(|k| k.0.as_slice()).collect();
        let news: Vec<&[u8]> = keys.iter().map(|k| k.1.as_slice()).collect();
        let rows = self.c.query(
            "SELECT d.old_sha, d.new_sha, d.added, d.removed
               FROM unnest($1::bytea[], $2::bytea[]) AS q(o, n)
               JOIN blob_diff d ON d.old_sha = q.o AND d.new_sha = q.n AND d.ver = $3",
            &[&olds, &news, &crate::churn::DIFF_VER],
        )?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let (o, n): (Vec<u8>, Vec<u8>) = (r.get(0), r.get(1));
                ((oid(&o), oid(&n)), (r.get(2), r.get(3)))
            })
            .collect())
    }

    fn put_diffs(&mut self, rows: &[((Oid, Oid), (i64, i64))]) -> Result<()> {
        for chunk in rows.chunks(5000) {
            let olds: Vec<&[u8]> = chunk.iter().map(|r| r.0 .0.as_slice()).collect();
            let news: Vec<&[u8]> = chunk.iter().map(|r| r.0 .1.as_slice()).collect();
            let added: Vec<i64> = chunk.iter().map(|r| r.1 .0).collect();
            let removed: Vec<i64> = chunk.iter().map(|r| r.1 .1).collect();
            self.c.execute(
                "INSERT INTO blob_diff (old_sha, new_sha, ver, added, removed)
                 SELECT o, n, $5, a, r FROM unnest($1::bytea[], $2::bytea[], $3::int8[], $4::int8[]) AS t(o, n, a, r)
                  ORDER BY o, n
                 ON CONFLICT DO NOTHING",
                &[&olds, &news, &added, &removed, &crate::churn::DIFF_VER],
            )?;
        }
        Ok(())
    }

    fn known_code_diffs(&mut self, keys: &[crate::churn::CodeKey]) -> Result<HashMap<crate::churn::CodeKey, (i64, i64)>> {
        let olds: Vec<&[u8]> = keys.iter().map(|k| k.0.as_slice()).collect();
        let news: Vec<&[u8]> = keys.iter().map(|k| k.1.as_slice()).collect();
        let langs: Vec<&str> = keys.iter().map(|k| k.2.as_str()).collect();
        let rows = self.c.query(
            "SELECT d.old_sha, d.new_sha, d.lang, d.added, d.removed
               FROM unnest($1::bytea[], $2::bytea[], $3::text[]) AS q(o, n, l)
               JOIN blob_code_diff d ON d.old_sha = q.o AND d.new_sha = q.n AND d.lang = q.l AND d.ver = $4",
            &[&olds, &news, &langs, &self.code_ver()],
        )?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let (o, n): (Vec<u8>, Vec<u8>) = (r.get(0), r.get(1));
                ((oid(&o), oid(&n), r.get(2)), (r.get(3), r.get(4)))
            })
            .collect())
    }

    fn put_code_diffs(&mut self, rows: &[(crate::churn::CodeKey, (i64, i64))]) -> Result<()> {
        let ver = self.code_ver();
        for chunk in rows.chunks(5000) {
            let olds: Vec<&[u8]> = chunk.iter().map(|r| r.0 .0.as_slice()).collect();
            let news: Vec<&[u8]> = chunk.iter().map(|r| r.0 .1.as_slice()).collect();
            let langs: Vec<&str> = chunk.iter().map(|r| r.0 .2.as_str()).collect();
            let added: Vec<i64> = chunk.iter().map(|r| r.1 .0).collect();
            let removed: Vec<i64> = chunk.iter().map(|r| r.1 .1).collect();
            self.c.execute(
                "INSERT INTO blob_code_diff (old_sha, new_sha, lang, ver, added, removed)
                 SELECT o, n, l, $6, a, r FROM unnest($1::bytea[], $2::bytea[], $3::text[], $4::int8[], $5::int8[]) AS t(o, n, l, a, r)
                  ORDER BY o, n, l
                 ON CONFLICT DO NOTHING",
                &[&olds, &news, &langs, &added, &removed, &ver],
            )?;
        }
        Ok(())
    }
}

impl PgMemo<'_> {
    /// Code diffs follow the readers' memo version and the code-diff algorithm's.
    fn code_ver(&self) -> i32 {
        self.ver * 100 + crate::churn::CODE_DIFF_VER
    }
}

#[derive(Clone)]
pub struct Job {
    pub id: i64,
    pub kind: String,
    pub payload: Value,
    pub attempts: i32,
    pub max_attempts: i32,
}

pub fn claim(c: &mut Client, worker: &str) -> Result<Option<Job>> {
    let row = c.query_opt(
        "UPDATE jobs SET status = 'running', started_at = now(), attempts = attempts + 1,
                         locked_by = $1, error = NULL
          WHERE id = (SELECT id FROM jobs
                       WHERE status = 'queued' AND run_after <= now()
                       ORDER BY priority DESC, id
                       LIMIT 1 FOR UPDATE SKIP LOCKED)
          RETURNING id, type, payload, attempts, max_attempts",
        &[&worker],
    )?;
    Ok(row.map(|r| Job {
        id: r.get(0),
        kind: r.get(1),
        payload: r.get(2),
        attempts: r.get(3),
        max_attempts: r.get(4),
    }))
}

/// Claim up to `n` more queued scans of the same source, neighbours first
/// (scan jobs are enqueued newest-first, so consecutive ids are adjacent in time).
pub fn claim_more_scans(c: &mut Client, worker: &str, source_id: i64, n: i64) -> Result<Vec<Job>> {
    let rows = c.query(
        "UPDATE jobs SET status = 'running', started_at = now(), attempts = attempts + 1,
                         locked_by = $1, error = NULL
          WHERE id IN (SELECT j.id FROM jobs j
                         JOIN snapshots sn ON sn.id = (j.payload->>'snapshot_id')::bigint
                        WHERE j.status = 'queued' AND j.type = 'scan_snapshot' AND j.run_after <= now()
                          AND sn.source_id = $2
                        ORDER BY j.priority DESC, j.id
                        LIMIT $3 FOR UPDATE OF j SKIP LOCKED)
          RETURNING id, type, payload, attempts, max_attempts",
        &[&worker, &source_id, &n],
    )?;
    Ok(rows
        .into_iter()
        .map(|r| Job { id: r.get(0), kind: r.get(1), payload: r.get(2), attempts: r.get(3), max_attempts: r.get(4) })
        .collect())
}

pub fn finish(c: &mut Client, id: i64) -> Result<()> {
    c.execute("UPDATE jobs SET status = 'done', finished_at = now() WHERE id = $1", &[&id])?;
    Ok(())
}

/// Retry with linear backoff, or give up.
pub fn fail(c: &mut Client, job: &Job, err: &str) -> Result<bool> {
    let retry = job.attempts < job.max_attempts;
    c.execute(
        "UPDATE jobs SET status = CASE WHEN $2 THEN 'queued' ELSE 'failed' END,
                         run_after = now() + make_interval(mins => attempts),
                         finished_at = CASE WHEN $2 THEN NULL ELSE now() END,
                         error = $3
          WHERE id = $1",
        &[&job.id, &retry, &err],
    )?;
    Ok(retry)
}

pub fn progress(c: &mut Client, id: i64, msg: &str) -> Result<()> {
    c.execute(
        "UPDATE jobs SET progress = jsonb_build_object('message', $2::text, 'at', now()) WHERE id = $1",
        &[&id, &msg],
    )?;
    Ok(())
}

/// Requeue jobs held by this scanner (any of its worker threads) when it died.
pub fn recover(c: &mut Client, base: &str) -> Result<u64> {
    Ok(c.execute(
        "UPDATE jobs SET status = 'queued', locked_by = NULL
          WHERE status = 'running' AND (locked_by = $1 OR locked_by LIKE $1 || '-%')",
        &[&base],
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::churn::DiffMemo;
    use std::sync::{Arc, Barrier};

    /// Two workers saving the same keys in opposite order must not deadlock.
    /// Needs a throw-away database with the migrations applied (`make test-db`).
    #[test]
    #[ignore = "needs TEST_DATABASE_URL"]
    fn concurrent_memo_writes_do_not_deadlock() {
        let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
        const ROUNDS: u32 = 15;
        const N: u32 = 5000;
        let barrier = Arc::new(Barrier::new(2));
        let workers: Vec<_> = [false, true]
            .into_iter()
            .map(|reverse| {
                let (url, barrier) = (url.clone(), barrier.clone());
                std::thread::spawn(move || {
                    let mut c = connect(&url).unwrap();
                    let mut errors = Vec::new();
                    for round in 0..ROUNDS {
                        let mut oids: Vec<Oid> = (0..N)
                            .map(|i| {
                                let mut o = [0u8; 20];
                                o[..4].copy_from_slice(&i.wrapping_mul(2_654_435_761).to_be_bytes());
                                o[4..8].copy_from_slice(&round.to_be_bytes());
                                o
                            })
                            .collect();
                        if reverse {
                            oids.reverse();
                        }
                        let trees: Vec<_> = oids.iter().map(|o| (*o, Agg::default())).collect();
                        let blobs: Vec<_> = oids
                            .iter()
                            .map(|o| BlobRow { oid: *o, lang: "Rust".into(), detected: "Rust".into(), counts: Counts::default(), bytes: 0 })
                            .collect();
                        let diffs: Vec<_> = oids.iter().map(|o| ((*o, *o), (1, 1))).collect();
                        let mut memo = PgMemo { c: &mut c, ver: 1 };
                        // collect errors instead of panicking, or the other thread hangs on the barrier
                        barrier.wait();
                        errors.extend(memo.put_trees(&trees).err().map(|e| format!("trees: {e:#}")));
                        barrier.wait();
                        errors.extend(memo.put_blobs(&blobs).err().map(|e| format!("blobs: {e:#}")));
                        barrier.wait();
                        errors.extend(memo.put_diffs(&diffs).err().map(|e| format!("diffs: {e:#}")));
                    }
                    errors
                })
            })
            .collect();
        let errors: Vec<String> = workers.into_iter().flat_map(|w| w.join().unwrap()).collect();
        assert!(errors.is_empty(), "{} failed writes, e.g. {}", errors.len(), errors[0]);
    }
}
