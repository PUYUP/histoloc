#!/usr/bin/env python3
"""Golden test: the Myers line counts must equal GitHub's code frequency, week by week.

usage: scripts/verify-github.py [base URL, default http://localhost:8080]

Checks every listed project whose repositories are on GitHub and small enough for GitHub to
publish the numbers (fewer than 10,000 commits). Needs no token. Exit status 1 on a difference.
"""
import datetime
import json
import sys
import time
import urllib.error
import urllib.request

BASE = (sys.argv[1] if len(sys.argv) > 1 else "http://localhost:8080").rstrip("/")

# Lines GitHub leaves out although its own commit pages count them: all commits of two authors, one
# with an invalid email (e5147a55f), one for a reason git data does not show (866589128, c5f6f6187).
LEFT_OUT = {"laravel/laravel": {"2016-10-23": (3, 3), "2021-06-27": (2, 2)}}


def get(url):
    req = urllib.request.Request(url, headers={"User-Agent": "histoloc-verify"})
    with urllib.request.urlopen(req, timeout=60) as r:
        return r.status, json.load(r) if r.status != 202 else None


def github(repo):
    """{week: (added, removed)}; GitHub answers 202 while it is still computing."""
    for _ in range(12):
        status, data = get(f"https://api.github.com/repos/{repo}/stats/code_frequency")
        if status == 200 and data:
            day = lambda t: str(datetime.datetime.fromtimestamp(t, datetime.timezone.utc).date())
            return {day(t): (a, -r) for t, a, r in data if a or r}
        time.sleep(10)
    raise RuntimeError("GitHub is still computing, try again later")


bad = 0
for p in get(f"{BASE}/api/projects")[1]:
    proj = get(f"{BASE}/api/projects/{p['id']}")[1]
    if not proj["myers"]:
        print(f"-     {p['name']}: no Myers counts")
        continue
    buckets = get(f"{BASE}/api/projects/{p['id']}/churn?bucket=week&algo=myers")[1]["buckets"]
    for src in proj["sources"]:
        if not src["url"].startswith("https://github.com/"):
            continue
        repo = src["url"].removeprefix("https://github.com/").removesuffix(".git") if hasattr(str, "removeprefix") \
            else src["url"][len("https://github.com/"):-len(".git")]
        ours = {b["at"][:10]: (b["added"], b["removed"]) for b in buckets if b["series"] == src["series"]}
        ours = {w: v for w, v in ours.items() if v != (0, 0)}
        try:
            theirs = github(repo)
        except (RuntimeError, urllib.error.HTTPError) as e:
            print(f"-     {p['name']} / {src['series']} ({repo}): {e}")
            continue
        for w, (a, r) in LEFT_OUT.get(repo, {}).items():
            t = theirs.get(w, (0, 0))
            theirs[w] = (t[0] + a, t[1] + r)
        # a source may start later than its repository (Laravel skeleton); the first week is partial then
        first = min(ours)
        if first != min(theirs):
            ours.pop(first)
            theirs = {w: v for w, v in theirs.items() if w > first}
        diff = sorted(w for w in set(ours) | set(theirs) if ours.get(w) != theirs.get(w))
        print(f"{'DIFF' if diff else 'OK  '}  {p['name']} / {src['series']} ({repo}): {len(theirs) - len(diff)} of {len(theirs)} weeks equal")
        for w in diff[:8]:
            print(f"        {w}: histoloc {ours.get(w)} GitHub {theirs.get(w)}")
        bad += bool(diff)
sys.exit(bool(bad))
