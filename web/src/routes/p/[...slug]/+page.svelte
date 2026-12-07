<script>
  import Delta from '$lib/Delta.svelte';
  import { page } from '$app/state';
  import { api } from '$lib/api.js';
  import { ago, lastCheck, refreshState } from '$lib/refresh.js';
  import { KINDS, addKinds, docsAsLines, kindMetric, num, day, sumKinds } from '$lib/fmt.js';
  import LocChart from '$lib/LocChart.svelte';
  import ChurnChart from '$lib/ChurnChart.svelte';
  import BarChart from '$lib/BarChart.svelte';
  import ActivityDialog from '$lib/ActivityDialog.svelte';
  import Share from '$lib/Share.svelte';
  import AIShare from '$lib/AIShare.svelte';
  import TeamRisk from '$lib/TeamRisk.svelte';
  import Benchmark from '$lib/Benchmark.svelte';
  import CodeLife from '$lib/CodeLife.svelte';
  import CommitSizes from '$lib/CommitSizes.svelte';
  import TestRatioChart from '$lib/TestRatioChart.svelte';
  import SimplifyWeeks from '$lib/SimplifyWeeks.svelte';
  import SurvivingCode from '$lib/SurvivingCode.svelte';
  import Languages from '$lib/Languages.svelte';

  let pid = $state(null);
  let project = $state(null);
  let points = $state([]);
  let jobs = $state(null);
  let error = $state('');
  let notice = $state('');

  let metric = $state('code');
  let visible = $state(new Set(['src', 'tests']));
  let view = $state('chart');

  // churn per commit
  let churn = $state(null);
  let bucket = $state(null); // chosen automatically from the time span until the user picks one
  let churnSeries = $state('all');
  let churnView = $state('chart');
  let weekWindow = $state('2y');
  // One choice for everything below "Changes", remembered in the browser. Until something is
  // chosen: git's own counts (Myers) of all files where available, as people know them from GitHub.
  const savedText = (k) => {
    try {
      return localStorage.getItem(`histoloc.${k}`);
    } catch {
      return null;
    }
  };
  function remember(k, v) {
    try {
      localStorage.setItem(`histoloc.${k}`, v);
    } catch {}
  }
  let algoChoice = $state(savedText('algo')); // null | 'myers' | 'histogram'
  let kindsChoice = $state(savedText('changeKinds')?.split(',').filter((k) => KINDS.includes(k)) ?? null);
  let algo = $derived(project?.myers && algoChoice !== 'histogram' ? 'myers' : 'histogram');
  let changeKinds = $derived(new Set(kindsChoice?.length ? kindsChoice : algo === 'myers' ? KINDS : ['src', 'tests']));
  let allChangeKinds = $derived(KINDS.every((k) => changeKinds.has(k)));
  let kindsText = $derived(allChangeKinds ? 'all files' : KINDS.filter((k) => changeKinds.has(k)).join(', '));
  function setAlgo(a) {
    algoChoice = a;
    remember('algo', a);
  }
  function setChangeKinds(set) {
    if (!set.size) return; // at least one
    kindsChoice = KINDS.filter((k) => set.has(k));
    remember('changeKinds', kindsChoice.join(','));
  }
  function toggleChangeKind(k) {
    const set = new Set(changeKinds);
    set.has(k) ? set.delete(k) : set.add(k);
    setChangeKinds(set);
  }
  let netLabel = $derived(algo === 'myers' ? 'Net lines' : 'Net code');
  let churnCount = $state('pr'); // pr = main line, a merge counts once; commit = every commit, like GitHub

  // contributors, activity, hotspots
  let period = $state('all');
  let peopleSort = $state('commits');
  // remembered in the browser across reloads and projects
  const saved = (k, def) => {
    try {
      const v = localStorage.getItem(`histoloc.${k}`);
      return v === null ? def : v === '1';
    } catch {
      return def;
    }
  };
  let bots = $state(saved('bots', false));
  let ai = $state(saved('ai', true)); // AI agents count like on GitHub until hidden
  $effect(() => {
    try {
      localStorage.setItem('histoloc.bots', bots ? '1' : '0');
      localStorage.setItem('histoloc.ai', ai ? '1' : '0');
    } catch {}
  });
  let people = $state(null);
  let activity = $state([]);
  let activityQuery = $state({ bucket: 'month', kinds: '' }); // what the activity charts were asked with
  let picked = $state(null); // the bar that was clicked, there or in the churn chart
  let churnQuery = $state({});
  let hotspots = $state([]);
  let aiReport = $state(null);
  let sizeReport = $state(null);
  let testRatioReport = $state(null);
  let simplifyReport = $state(null);
  let riskReport = $state(null);
  let benchmarkReport = $state(null);
  let lifeReport = $state(null);

  async function load() {
    try {
      const [p, s] = await Promise.all([api.project(pid), api.series(pid)]);
      project = p;
      points = s;
      api.risk(pid).then((r) => (riskReport = r)).catch(() => {});
      api.benchmark(pid).then((r) => (benchmarkReport = r)).catch(() => {});
      api.life(pid).then((r) => (lifeReport = r)).catch(() => {});
    } catch (e) {
      error = e.message;
    }
    loadChurn();
    loadSizes();
    loadTestRatio();
    loadSimplify();
  }

  function autoBucket() {
    const ts = points.filter((p) => p.at).map((p) => +new Date(p.at));
    const days = ts.length ? (Math.max(...ts) - Math.min(...ts)) / 864e5 : 0;
    return days < 150 ? 'week' : days < 4 * 365 ? 'month' : 'quarter';
  }

  let churnLoading = $state(false); // the numbers shown still belong to the previous choice
  let churnSeq = 0; // only the latest request may update the chart
  async function loadChurn() {
    if (!pid) return;
    const seq = ++churnSeq;
    churnLoading = true;
    const b = bucket ?? autoBucket();
    try {
      const q = { bucket: b, kinds: [...changeKinds].join(','), count: churnCount, algo };
      const c = await api.churn(pid, q.bucket, q.kinds, q.count, q.algo);
      if (seq === churnSeq) {
        churn = c;
        churnQuery = q;
      }
    } catch (e) {
      if (seq === churnSeq) churn = null;
    }
    if (seq === churnSeq) churnLoading = false;
  }

  let sizeSeq = 0;
  async function loadSizes() {
    if (!pid) return;
    const seq = ++sizeSeq;
    const series = churnSeries === 'all' ? '' : churnSeries;
    const b = bucket ?? autoBucket();
    try {
      const r = await api.sizes(pid, {
        bucket: b === 'day' ? 'week' : b,
        series,
        kinds: [...changeKinds].join(','),
        count: churnCount,
        algo
      });
      if (seq === sizeSeq) sizeReport = r;
    } catch {
      if (seq === sizeSeq) sizeReport = null;
    }
  }

  let testRatioSeq = 0;
  async function loadTestRatio() {
    if (!pid) return;
    const seq = ++testRatioSeq;
    const series = churnSeries === 'all' ? '' : churnSeries;
    try {
      const r = await api.testRatio(pid, { series, count: churnCount, algo });
      if (seq === testRatioSeq) testRatioReport = r;
    } catch {
      if (seq === testRatioSeq) testRatioReport = null;
    }
  }

  let simplifySeq = 0;
  async function loadSimplify() {
    if (!pid) return;
    const seq = ++simplifySeq;
    const series = churnSeries === 'all' ? '' : churnSeries;
    try {
      const r = await api.simplify(pid, { series, count: churnCount, algo });
      if (seq === simplifySeq) simplifyReport = r;
    } catch {
      if (seq === simplifySeq) simplifyReport = null;
    }
  }

  let peopleSeq = 0; // only the latest request may update the tables
  async function loadPeople() {
    if (!pid) return;
    const seq = ++peopleSeq;
    const series = churnSeries === 'all' ? '' : churnSeries;
    const kinds = [...changeKinds].join(',');
    const b = bucket ?? autoBucket();
    const aq = { bucket: b === 'day' ? 'week' : b, series, bots: bots ? 1 : 0, ai: ai ? 1 : 0, algo, kinds };
    try {
      api.ai(pid, { bucket: b === 'day' ? 'week' : b, series, kinds, algo }).then((r) => { if (seq === peopleSeq) aiReport = r; }).catch(() => {});
      const [c, a, h] = await Promise.all([
        api.contributors(pid, { period, series, kinds, bots: bots ? 1 : 0, ai: ai ? 1 : 0, algo, sort: peopleSort, limit: 25 }),
        api.activity(pid, aq),
        api.hotspots(pid, { period, series, kinds, bots: bots ? 1 : 0, ai: ai ? 1 : 0, algo, limit: 25 })
      ]);
      if (seq !== peopleSeq) return; // a newer filter choice is already on its way
      people = c;
      activity = a;
      activityQuery = aq;
      hotspots = h;
    } catch (e) {
      if (seq === peopleSeq) people = null;
    }
  }

  $effect(() => {
    period; peopleSort; bots; ai; churnSeries; changeKinds; algo; bucket;
    if (pid && points.length) loadPeople();
  });

  // set when only part of the history has been analysed for churn, people and hotspots
  let churnSince = $derived((project?.sources ?? []).map((s) => s.churn_since).filter(Boolean).sort().at(-1) ?? null);
  let allLabel = $derived(churnSince ? `Since ${churnSince}` : 'All time');

  const yr = (d) => new Date(d).getUTCFullYear();
  let commitBars = $derived(activity.map((a) => ({ at: a.at, value: a.commits })));
  let authorBars = $derived(activity.map((a) => ({
    at: a.at, value: a.authors, extra: a.new_authors && !churnSince ? `${num(a.new_authors)} first-time contributors` : ''
  })));

  // refetch when the bucket or the kind filter changes
  $effect(() => {
    bucket;
    changeKinds;
    churnCount;
    algo;
    if (pid && points.length) loadChurn();
  });

  $effect(() => {
    bucket;
    changeKinds;
    churnCount;
    churnSeries;
    algo;
    if (pid && points.length) loadSizes();
  });

  $effect(() => {
    churnCount;
    churnSeries;
    algo;
    if (pid && points.length) {
      loadTestRatio();
      loadSimplify();
    }
  });

  let churnSeriesNames = $derived([...new Set((churn?.buckets ?? []).map((b) => b.series))]);
  // sum the chosen series per bucket
  let churnBuckets = $derived.by(() => {
    const m = new Map();
    for (const b of churn?.buckets ?? []) {
      if (churnSeries !== 'all' && b.series !== churnSeries) continue;
      const k = b.at;
      const t = m.get(k) ?? { at: k, commits: 0, added: 0, removed: 0, net_code: 0 };
      t.commits += b.commits; t.added += b.added; t.removed += b.removed; t.net_code += b.net_code;
      m.set(k, t);
    }
    return [...m.values()].sort((a, b) => +new Date(a.at) - +new Date(b.at));
  });
  const pickChurn = (b, label) => (picked = {
    list: 'churn/commits', at: b.at, label, query: { ...churnQuery, series: churnSeries === 'all' ? '' : churnSeries }
  });
  let visibleChurnBuckets = $derived.by(() => {
    if ((bucket ?? autoBucket()) !== 'week' || weekWindow === 'all') return churnBuckets;
    const n = weekWindow === '52w' ? 52 : 104;
    return churnBuckets.length > n ? churnBuckets.slice(-n) : churnBuckets;
  });
  let simplifyHighlight = $derived(
    (bucket ?? autoBucket()) === 'week'
      ? new Set((simplifyReport?.all_weeks ?? []).map((d) => +new Date(d)))
      : new Set()
  );
  let churnTotals = $derived(visibleChurnBuckets.reduce((t, b) => ({
    commits: t.commits + b.commits, added: t.added + b.added, removed: t.removed + b.removed
  }), { commits: 0, added: 0, removed: 0 }));

  $effect(() => {
    const slug = page.params.slug;
    error = '';
    api.resolve(slug).then((r) => { pid = r.id; }).catch((e) => (error = e.message));
  });

  // live job progress; reload data whenever the amount of pending work changes
  $effect(() => {
    if (!pid) return;
    load();
    const es = api.events(pid);
    let lastPending = -1;
    es.addEventListener('jobs', (ev) => {
      jobs = JSON.parse(ev.data);
      const pending = jobs.queued + jobs.running;
      if (lastPending !== -1 && pending !== lastPending) load();
      lastPending = pending;
    });
    return () => es.close();
  });

  let orgSlug = $derived(project?.slug?.includes('/') ? project.slug.split('/').slice(0, -1).join('/') : '');
  let checked = $derived(lastCheck(project?.sources));
  let lastCommit = $derived(heads.map((p) => p.at).filter(Boolean).sort((a, b) => +new Date(a) - +new Date(b)).at(-1));
  let now = $state(Date.now());
  $effect(() => {
    project; // a fresh answer is measured from now, not from the last tick
    now = Date.now();
    const t = setInterval(() => (now = Date.now()), 30_000);
    return () => clearInterval(t);
  });

  let copied = $state(false);
  async function copyLink() {
    try {
      await navigator.clipboard.writeText(`${location.origin}/p/${project.slug}`);
      copied = true;
      setTimeout(() => (copied = false), 2000);
    } catch {}
  }

  let checking = $state(false);
  let refreshSeq = 0; // leaving the project ends the wait
  $effect(() => {
    pid;
    return () => { refreshSeq++; notice = ''; checking = false; };
  });
  async function refresh() {
    const seq = ++refreshSeq;
    const id = pid;
    notice = '';
    checking = true;
    try {
      const before = (await api.project(id)).sources;
      const r = await api.refresh(id);
      if (seq !== refreshSeq) return;
      if (!r.queued) {
        notice = r.message;
      } else {
        // a check often takes less time than the gap between two progress events, so ask for the result
        let state = refreshState(before, before, r.queued);
        notice = state.text;
        while (!state.done) {
          await new Promise((ok) => setTimeout(ok, 2000));
          if (seq !== refreshSeq) return;
          const now = await api.project(id).catch(() => null); // a lost connection: ask again
          if (seq !== refreshSeq) return;
          if (!now) continue;
          state = refreshState(before, now.sources, r.queued);
          notice = state.text;
        }
        load();
      }
    } catch (e) {
      if (seq === refreshSeq) notice = e.message;
    }
    if (seq === refreshSeq) checking = false;
  }

  function toggle(k) {
    const s = new Set(visible);
    s.has(k) ? s.delete(k) : s.add(k);
    visible = s;
  }


  let releases = $derived(
    points.filter((p) => p.kind !== 'daily').slice().reverse()
  );
  // today = HEAD of every repository of the project, or the newest snapshot when none tracks HEAD
  let heads = $derived(points.filter((p) => p.kind === 'head'));
  let today = $derived(heads.length ? heads : points.slice(-1));
  let latest = $derived(today.length ? { by_kind: addKinds(today) } : null);
  // counted by line rules 2: every file as git counts it, with text lines apart
  let hasText = $derived(latest ? sumKinds(latest.by_kind, 'text') > 0 : false);
  let todayText = $derived(today.length > 1 ? ` · ${today.map((p) => p.series).sort().join(' + ')}` : '');
</script>

<svelte:head><title>{project?.name ?? 'Project'} · histoloc</title></svelte:head>

{#if error}
  <p class="card err">{error}</p>
{:else if project}
  <div class="head">
    <div>
      <h1>{project.name}</h1>
      <div class="muted">{project.description || project.slug}</div>
      <div class="muted small checked">
        {#if checked}<span title={new Date(checked.at).toLocaleString()}>{checked.failed ? 'Last check failed' : 'Last checked'} {ago(checked.at, now)}</span>{:else}Not checked yet{/if}{#if lastCommit}{' · '}<span title={new Date(lastCommit).toLocaleString()}>latest commit {day(lastCommit)}</span>{/if}
      </div>
    </div>
    <div class="actions"><button onclick={copyLink}>{copied ? 'Link copied' : 'Copy link'}</button><a href="/report/{project.slug}">Report</a>{#if orgSlug}<a href="/org/{orgSlug}">Portfolio</a>{/if}<a href="/compare?p={encodeURIComponent(project.slug)}">Compare</a><button onclick={refresh} disabled={checking}>Refresh</button></div>
  </div>
  {#if notice}<p class="muted" role="status">{notice}</p>{/if}

  {#if jobs && (jobs.queued || jobs.running)}
    <div class="card progress">
      <b>Scanning</b> · {num(jobs.running)} running, {num(jobs.queued)} queued
      {#if jobs.queue_position}· {num(jobs.queue_position)} jobs ahead in the global queue{/if}
      {#if jobs.progress}<div class="muted">{jobs.progress.message}</div>{/if}
    </div>
  {/if}

  {#if latest}
    <div class="tiles">
      <div class="card tile"><div class="muted">Code today</div><div class="big">{num(sumKinds(latest.by_kind, 'code'))}</div><div class="muted small">without comments and blank lines{todayText}</div></div>
      {#if hasText}
        <div class="card tile"><div class="muted">Total lines</div><div class="big">{num(sumKinds(latest.by_kind, 'lines'))}</div><div class="muted small">every line as git counts it: code + comments + blank + text</div></div>
        <div class="card tile"><div class="muted">Comments</div><div class="big">{num(sumKinds(latest.by_kind, 'comment'))}</div><div class="muted small">lines the program runs the same without</div></div>
        <div class="card tile"><div class="muted">Text</div><div class="big">{num(sumKinds(latest.by_kind, 'text'))}</div><div class="muted small">documentation, data and other files that are no program</div></div>
      {:else}
        <div class="card tile"><div class="muted">Total lines</div><div class="big">{num(sumKinds(latest.by_kind, 'lines'))}</div><div class="muted small">code + comments + blank lines</div></div>
        <div class="card tile"><div class="muted">Comments</div><div class="big">{num(sumKinds(latest.by_kind, 'comment'))}</div><div class="muted small">including Markdown text</div></div>
      {/if}
      <div class="card tile"><div class="muted">Docs</div><div class="big">{num(sumKinds(latest.by_kind, 'lines', new Set(['docs'])))}</div><div class="muted small">all lines, including Markdown files</div></div>
      <div class="card tile"><div class="muted">Files</div><div class="big">{num(sumKinds(latest.by_kind, 'files'))}</div></div>
      <div class="card tile"><div class="muted">Snapshots</div><div class="big">{num(points.length)}</div></div>
    </div>
  {/if}

  <div class="card">
    <div class="controls">
      <div class="seg" role="group" aria-label="metric">
        {#each [['code', 'Code'], ['lines', 'Total lines'], ['comment', 'Comments'], ['blank', 'Blank'], ...(hasText ? [['text', 'Text']] : []), ['files', 'Files']] as [m, l]}
          <button class:on={metric === m} onclick={() => (metric = m)}>{l}</button>
        {/each}
      </div>
      <div class="seg" role="group" aria-label="kinds">
        {#each KINDS as k}
          <button class:on={visible.has(k)} onclick={() => toggle(k)}>{k}</button>
        {/each}
      </div>
      <div class="seg" role="group" aria-label="view">
        <button class:on={view === 'chart'} onclick={() => (view = 'chart')}>Chart</button>
        <button class:on={view === 'table'} onclick={() => (view = 'table')}>Table</button>
      </div>
    </div>

    {#if view === 'chart'}
      <LocChart {points} {metric} {visible} />
    {:else}
      <div class="scroll">
        <table>
          <thead><tr><th>Date</th><th>Series</th><th>Ref</th>{#each KINDS.filter((k) => visible.has(k)) as k}<th class="num">{k}{docsAsLines(k, metric) ? ' (all lines)' : ''}</th>{/each}</tr></thead>
          <tbody>
            {#each points.slice().reverse() as p}
              <tr>
                <td>{day(p.at)}</td><td>{p.series}</td><td><a href="/s/{p.id}">{p.ref}</a></td>
                {#each KINDS.filter((k) => visible.has(k)) as k}<td class="num">{num(sumKinds(p.by_kind, kindMetric(k, metric), new Set([k])))}</td>{/each}
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
  </div>

  <h2 class="part">Languages</h2>
  <div class="card"><Languages {pid} /></div>

  <h2 class="part">Changes</h2>
  <div class="card options">
    <div class="opt">
      <span class="muted">Diff</span>
      <div class="seg" role="group" aria-label="diff algorithm">
        <button class:on={algo === 'myers'} disabled={!project.myers} onclick={() => setAlgo('myers')}
          title={project.myers ? '' : 'Only for whole repositories with fewer than 10,000 commits'}>Myers (Git default, GitHub)</button>
        <button class:on={algo === 'histogram'} onclick={() => setAlgo('histogram')}>Histogram (Gitea, Gerrit)</button>
      </div>
    </div>
    <div class="opt">
      <span class="muted">Files</span>
      <div class="seg" role="group" aria-label="changed files">
        <button class:on={allChangeKinds} onclick={() => setChangeKinds(new Set(allChangeKinds ? ['src', 'tests'] : KINDS))}>All</button>
        {#each KINDS as k}
          <button class:on={changeKinds.has(k)} onclick={() => toggleChangeKind(k)}>{k}</button>
        {/each}
      </div>
    </div>
    {#if churnSeriesNames.length > 1}
      <div class="opt">
        <span class="muted">Series</span>
        <div class="seg" role="group" aria-label="series">
          {#each ['all', ...churnSeriesNames] as sname}
            <button class:on={churnSeries === sname} onclick={() => (churnSeries = sname)}>{sname}</button>
          {/each}
        </div>
      </div>
    {/if}
    <p class="muted small opt-note">
      {#if algo === 'myers'}
        Lines as <code>git log --numstat</code> counts them: a moved file is removed and added, and days are the author's own.
        {#if allChangeKinds}Code churn then equals GitHub's code frequency page, except for rare commits that GitHub leaves out.
        {:else}<b>GitHub counts all files:</b> choose All to compare.{/if}
      {:else}
        Moving a file without changing it counts as 0 lines, files without a known language are left out, and days are in UTC.
        {#if !project.myers}Myers is offered for whole repositories with fewer than 10,000 commits, as on GitHub.{/if}
      {/if}
      Applies to code churn, AI contribution, contributors, activity and hotspots.{#if churnSince}{' '}They cover commits since {churnSince}, not the whole history.{/if}
    </p>
  </div>

  <h3>Code churn</h3>
  <div class="card">
    <div class="controls">
      <div class="seg" role="group" aria-label="bucket">
        {#each [['week', 'Week'], ['month', 'Month'], ['quarter', 'Quarter'], ['year', 'Year']] as [b, l]}
          <button class:on={(bucket ?? autoBucket()) === b} onclick={() => (bucket = b)}>{l}</button>
        {/each}
      </div>
      {#if algo === 'histogram'}
        <div class="seg" role="group" aria-label="count">
          <button class:on={churnCount === 'pr'} onclick={() => (churnCount = 'pr')}>Per PR</button>
          <button class:on={churnCount === 'commit'} onclick={() => (churnCount = 'commit')}>Per commit</button>
        </div>
      {/if}
      <div class="seg" role="group" aria-label="view">
        <button class:on={churnView === 'chart'} onclick={() => (churnView = 'chart')}>Chart</button>
        <button class:on={churnView === 'table'} onclick={() => (churnView = 'table')}>Table</button>
      </div>
      {#if (bucket ?? autoBucket()) === 'week' && churnBuckets.length > 52}
        <div class="seg" role="group" aria-label="weekly range">
          {#each [['52w', '52w'], ['2y', '2y'], ['all', 'All']] as [w, l]}
            <button class:on={weekWindow === w} onclick={() => (weekWindow = w)}>{l}</button>
          {/each}
        </div>
      {/if}
    </div>
    <div class:stale={churnLoading} aria-busy={churnLoading}>
    <p class="muted small churn-sum">
      {num(churnTotals.commits)} commits · <Delta v={churnTotals.added} kind="add" /> / <Delta v={churnTotals.removed} kind="del" /> lines
      ({kindsText}){#if churn?.pending}{' '}· analysing: {num(churn.done)} of {num(churn.done + churn.pending)} commits done{/if}{#if churnLoading}{' '}· <b>updating…</b>{/if}
    </p>
    {#if churnView === 'chart'}
      <ChurnChart buckets={visibleChurnBuckets} bucket={bucket ?? autoBucket()} {netLabel} highlight={simplifyHighlight} onpick={pickChurn} />
    {:else}
      <div class="scroll">
        <table>
          <thead><tr><th>Period</th><th class="num">Commits</th><th class="num">Added</th><th class="num">Removed</th><th class="num">{netLabel}</th></tr></thead>
          <tbody>
            {#each visibleChurnBuckets.slice().reverse() as b}
              <tr>
                <td>{day(b.at)}</td><td class="num">{#if b.commits}<button class="link" onclick={() => pickChurn(b, `${churnQuery.bucket} from ${day(b.at)}`)}>{num(b.commits)}</button>{:else}0{/if}</td>
                <td class="num"><Delta v={b.added} kind="add" /></td><td class="num"><Delta v={b.removed} kind="del" /></td>
                <td class="num"><Delta v={b.net_code} kind="net" /></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    </div>
  </div>

  <p class="muted small note">
    {#if algo === 'histogram' && churnCount === 'pr'}
      A merged pull request counts once, with its end result; commits made directly on the main branch count one by one.
    {:else}
      Every commit except merges counts, including those inside merged pull requests.
    {/if}
    Weeks start on Sunday.
  </p>

  <h3>Change size</h3>
  <div class="card"><CommitSizes report={sizeReport} bucket={(bucket ?? autoBucket()) === 'day' ? 'week' : (bucket ?? autoBucket())} {kindsText} /></div>

  <h3>Test ratio in new code</h3>
  <div class="card"><TestRatioChart report={testRatioReport} /></div>

  <h3>Simplification weeks</h3>
  <div class="card"><SimplifyWeeks report={simplifyReport} onpick={(at) => (picked = { list: 'churn/commits', at, label: `week of ${day(at)}`, query: { bucket: 'week', kinds: 'src,tests', count: churnCount, algo, series: churnSeries === 'all' ? '' : churnSeries } })} /></div>

  <h3>AI contribution</h3>
  <div class="card"><AIShare report={aiReport} bucket={bucket ?? autoBucket()} {kindsText} /></div>

  <h3>Contributors</h3>
  <div class="card">
    <div class="controls">
      <div class="seg" role="group" aria-label="period">
        {#each [['all', allLabel], ['5y', '5 years'], ['1y', '12 months'], ['90d', '90 days']] as [v, l]}
          <button class:on={period === v} onclick={() => (period = v)}>{l}</button>
        {/each}
      </div>
      <div class="seg" role="group" aria-label="sort">
        <button class:on={peopleSort === 'commits'} onclick={() => (peopleSort = 'commits')}>By commits</button>
        <button class:on={peopleSort === 'lines'} onclick={() => (peopleSort = 'lines')}>By lines</button>
      </div>
      <label class="check"><input type="checkbox" bind:checked={ai} /> include AI agents</label>
      <label class="check"><input type="checkbox" bind:checked={bots} /> include bots</label>
    </div>
    {#if people}
      <p class="muted small churn-sum">
        {num(people.total)} people · {num(people.commits)} commits{churnSeries !== 'all' ? ` · ${churnSeries}` : ''} · lines count {kindsText}
        · a commit counts for its author and every co-author (like GitHub); {algo === 'myers' ? 'so do its lines' : 'lines are credited to the author'}
        · every non-merge commit, including those inside merged pull requests
      </p>
      <div class="scroll">
        <table>
          <thead><tr><th class="num">#</th><th>Name</th><th class="num">Commits</th><th class="num">As author</th><th class="num">Co-authored</th><th class="num">Added</th><th class="num">Removed</th><th class="num">{netLabel}</th><th>Active</th><th>Mostly in</th></tr></thead>
          <tbody>
            {#each people.people as p, i}
              <tr>
                <td class="num muted">{i + 1}</td>
                <td>{#if p.login}<a href="https://github.com/{p.login}" target="_blank" rel="noopener noreferrer" title="@{p.login} on GitHub">{p.name}</a>{:else}{p.name}{/if}{#if p.ai} <span class="tagbot" title="AI coding agent">AI</span>{/if}{#if p.bot} <span class="tagbot">bot</span>{/if}</td>
                <td class="num">{num(p.commits)}</td>
                <td class="num">{p.as_author ? num(p.as_author) : ''}</td>
                <td class="num">{p.co_authored ? num(p.co_authored) : ''}</td>
                <td class="num"><Delta v={p.added} kind="add" /></td>
                <td class="num"><Delta v={p.removed} kind="del" /></td>
                <td class="num"><Delta v={p.net_code} kind="net" /></td>
                <td class="nowrap">{yr(p.first) === yr(p.last) ? yr(p.first) : `${yr(p.first)}–${yr(p.last)}`}</td>
                <td class="muted small">{p.components.join(', ')}</td>
              </tr>
            {:else}
              <tr><td colspan="10" class="muted">No analysed commits in this period yet.</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <p class="muted">Loading…</p>
    {/if}
  </div>

  <h3>Activity</h3>
  <div class="card">
    <div class="multiples">
      <BarChart buckets={commitBars} bucket={activityQuery.bucket} title="Commits" unit="commits" onpick={(b, label) => (picked = { list: 'activity/commits', query: activityQuery, at: b.at, label })} />
      <BarChart buckets={authorBars} bucket={activityQuery.bucket} title="Active contributors" unit="people" onpick={(b, label) => (picked = { list: 'activity/people', query: activityQuery, at: b.at, label })} />
    </div>
  </div>
  {#if picked}
    <ActivityDialog {pid} {...picked} showSeries={project.sources.length > 1 && churnSeries === 'all'} onclose={() => (picked = null)} />
  {/if}

  <h3>Hotspots</h3>
  <div class="card scroll">
    <p class="muted small churn-sum">Files changed by the most commits{period === 'all' ? '' : ' in the selected period'}.</p>
    <table>
      <thead><tr><th>File</th><th>Component</th><th class="num">Commits</th><th class="num">People</th><th class="num">Added</th><th class="num">Removed</th><th>Last change</th></tr></thead>
      <tbody>
        {#each hotspots as h}
          <tr>
            <td class="path">{#if h.url}<a href={h.url} target="_blank" rel="noopener noreferrer" title={h.exists ? 'Open the file as of its last change' : 'No longer at this path: opens its last version'}>{h.path}</a>{:else}{h.path}{/if}{#if h.moved_to}<div class="muted small">moved {day(h.gone_at)} to {#if h.moved_url}<a href={h.moved_url} target="_blank" rel="noopener noreferrer">{h.moved_to}</a>{:else}{h.moved_to}{/if}</div>{:else if !h.exists} <span class="muted">(deleted{h.gone_at ? ` ${day(h.gone_at)}` : ''})</span>{/if}{#if h.former?.length}<div class="muted small" title={h.former.join('\n')}>includes its time as {h.former.slice(0, 2).join(', ')}{h.former.length > 2 ? ` and ${h.former.length - 2} more` : ''}</div>{/if}{#if churnSeriesNames.length > 1}<div class="muted small">{h.series}</div>{/if}</td>
            <td>{h.component}</td>
            <td class="num">{num(h.commits)}</td>
            <td class="num">{num(h.authors)}</td>
            <td class="num"><Delta v={h.added} kind="add" /></td>
            <td class="num"><Delta v={h.removed} kind="del" /></td>
            <td>{day(h.last)}</td>
          </tr>
        {:else}
          <tr><td colspan="7" class="muted">No analysed commits yet.</td></tr>
        {/each}
      </tbody>
    </table>
  </div>

  <h2 class="part">Life of code</h2>
  <div class="card"><CodeLife report={lifeReport} multi={project.sources.length > 1} /><SurvivingCode {pid} multi={project.sources.length > 1} /></div>

  <h2 class="part">Team risk</h2>
  <div class="card"><TeamRisk report={riskReport} multi={project.sources.length > 1} /></div>

  <h2 class="part">Benchmark</h2>
  <div class="card"><Benchmark report={benchmarkReport} /></div>

  <h2 class="part">Releases</h2>
  <p class="muted small since">Lines vs previous compare with the release before it in the same major version; the first release of a major with the first one of the major before. They always use the Histogram diff, over all kinds of files.</p>
  <div class="card scroll">
    <table>
      <thead><tr><th>Release</th><th>Series</th><th>Date</th><th class="num">Code</th><th class="num">Total lines</th><th class="num">Comments</th><th class="num">Files</th><th class="num">Lines vs previous</th></tr></thead>
      <tbody>
        {#each releases as r}
          <tr>
            <td><a href="/s/{r.id}">{r.ref}</a>{#if r.prerelease}<span class="muted"> pre</span>{/if}</td>
            <td>{r.series}</td>
            <td>{day(r.at)}</td>
            <td class="num">{num(sumKinds(r.by_kind, 'code'))}</td>
            <td class="num">{num(sumKinds(r.by_kind, 'lines'))}</td>
            <td class="num">{num(sumKinds(r.by_kind, 'comment'))}</td>
            <td class="num">{num(sumKinds(r.by_kind, 'files'))}</td>
            <td class="num">
              {#if r.added != null}<Delta v={r.added} kind="add" /> <span class="muted">/</span> <Delta v={r.removed} kind="del" />{#if r.base_ref}<div class="muted small">vs {r.base_ref}</div>{/if}{:else}<span class="muted">—</span>{/if}
            </td>
          </tr>
        {:else}
          <tr><td colspan="8" class="muted">No releases scanned yet.</td></tr>
        {/each}
      </tbody>
    </table>
  </div>

  <h2>Badge for your README</h2>
  <div class="card"><Share slug={project.slug} name={project.name} /></div>

  <h2>Sources</h2>
  <div class="card">
    <div class="wide"><table>
      <thead><tr><th>Series</th><th>Repository</th><th>Snapshots</th><th>Last checked</th></tr></thead>
      <tbody>
        {#each project.sources as s}
          <tr>
            <td>{s.series}</td>
            <td><a href={s.url.replace(/\.git$/, '')} rel="noopener">{s.url.replace(/^https:\/\/|\.git$/g, '')}</a></td>
            <td>{Object.entries(s.status).map(([k, v]) => `${v} ${k}`).join(', ') || '—'}</td>
            <td>{day(s.last_checked_at)}{#if s.last_error}<div class="err small">{s.last_error}</div>{/if}</td>
          </tr>
        {/each}
      </tbody>
    </table></div>
  </div>
{:else}
  <p class="muted">Loading…</p>
{/if}

<style>
  .head { display: flex; flex-wrap: wrap; gap: 8px 16px; justify-content: space-between; align-items: flex-start; margin: 8px 0 12px; }
  .head > div:first-child { flex: 1 1 300px; min-width: 0; overflow-wrap: anywhere; }
  .link { padding: 0; border: 0; background: none; color: var(--accent); font-size: inherit; }
  .link:hover { text-decoration: underline; }
  h1 { margin: 0; font-size: 26px; }
  h2 { font-size: 16px; margin: 28px 0 10px; }
  .err { color: var(--danger); }
  .small { font-size: 12px; }
  .progress { margin-bottom: 12px; font-size: 14px; }
  .tiles { display: grid; grid-template-columns: repeat(3, 1fr); gap: 12px; margin-bottom: 12px; }
  .tile { padding: 12px 16px; }
  .big { font-size: 24px; font-weight: 650; font-variant-numeric: tabular-nums; margin-top: 2px; }
  .controls { display: flex; gap: 12px; flex-wrap: wrap; margin-bottom: 12px; }
  .seg { display: inline-flex; }
  .seg button { border-radius: 0; margin-left: -1px; padding: 5px 11px; font-size: 13px; }
  .seg button:first-child { border-radius: 7px 0 0 7px; }
  .seg button:last-child { border-radius: 0 7px 7px 0; }
  .seg button.on { background: var(--text-primary); color: var(--surface-1); border-color: var(--text-primary); }
  .scroll { max-height: 460px; overflow: auto; }
  .stale { opacity: .45; }
  .checked { margin-top: 4px; }
  .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 16px; }
  .part { font-size: 19px; margin-top: 34px; }
  h3 { font-size: 16px; margin: 24px 0 10px; }
  .options { display: flex; flex-direction: column; gap: 10px; }
  .opt { display: flex; align-items: center; gap: 12px; flex-wrap: wrap; font-size: 13px; }
  .opt > span { width: 42px; }
  .opt-note { margin: 0; }
  .note { margin: 8px 2px 0; }
  .since { margin: -4px 0 10px; }
  .churn-sum { margin: -4px 0 8px; }
  .check { display: inline-flex; align-items: center; gap: 6px; font-size: 13px; color: var(--text-secondary); }
  .tagbot { font-size: 11px; color: var(--text-secondary); border: 1px solid var(--border); border-radius: 4px; padding: 0 4px; }
  .multiples { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 20px; }
  .path { min-width: 220px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12.5px; word-break: break-all; }
  @media (max-width: 800px) { .multiples { grid-template-columns: minmax(0, 1fr); } }
  @media (max-width: 700px) { .tiles { grid-template-columns: repeat(2, 1fr); } }
</style>
