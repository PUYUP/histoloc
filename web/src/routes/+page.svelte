<script>
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { session } from '$lib/session.svelte.js';
  import { api } from '$lib/api.js';
  import { metricOf, num, short, day } from '$lib/fmt.js';

  let projects = $state([]);
  let projectsLoading = $state(true);
  let highlights = $state(null);
  let highlightsLoading = $state(true);
  let indexReport = $state(null);
  let indexLoading = $state(true);
  let globalAI = $state(null);
  let globalAILoading = $state(true);
  let error = $state('');
  let url = $state(page.url.searchParams.get('url') ?? ''); // filled in again after signing in
  let busy = $state(false);

  const pct = (v) => `${(100 * v).toFixed(1)}%`;
  const AI_NAME = {
    claude: 'Claude', amp: 'Amp', cursor: 'Cursor', copilot: 'GitHub Copilot',
    codex: 'Codex', gemini: 'Gemini', 'google-agent': 'Google Agent',
    devin: 'Devin', jules: 'Jules', openhands: 'OpenHands', aider: 'Aider',
    droid: 'Droid', sweep: 'Sweep', other: 'Other AI'
  };

  $effect(() => {
    api.projects().then((p) => (projects = p)).catch((e) => (error = e.message)).finally(() => (projectsLoading = false));
    api.highlights().then((h) => (highlights = h)).catch(() => {}).finally(() => (highlightsLoading = false));
    api.index().then((r) => (indexReport = r)).catch(() => {}).finally(() => (indexLoading = false));
    api.globalAI().then((r) => (globalAI = r)).catch(() => {}).finally(() => (globalAILoading = false));
  });

  async function submit(e) {
    e.preventDefault();
    busy = true;
    error = '';
    try {
      const r = await api.submit(url);
      goto(`/p/${r.slug}`);
    } catch (err) {
      if (err.login) return goto(`/login?next=${encodeURIComponent('/?url=' + encodeURIComponent(url))}`);
      error = err.message;
    } finally {
      busy = false;
    }
  }
</script>

<svelte:head><title>histoloc</title></svelte:head>

<section class="card submit">
  <h1>How big was it, and when?</h1>
  <p class="muted">Lines of code for every release and every day of a repository's history. Paste any public repository.</p>
  <form onsubmit={submit}>
    <input bind:value={url} placeholder="https://github.com/owner/repo" required aria-label="Repository URL" />
    <button class="primary" disabled={busy}>{busy ? 'Checking…' : 'Count it'}</button>
  </form>
  {#if error}<p class="err">{error}</p>{/if}
  {#if session.submit_needs_login && !session.user}<p class="muted small hint">Adding a new repository needs a free sign-in. Reading does not.</p>{/if}
</section>

<section class="highlights">
  <div class="card hl">
    <div class="hl-head">
      <h3>Weekly LOC Index</h3>
      <a class="small" href="/index">complete list</a>
    </div>
    {#if indexLoading}
      <p class="muted small empty">Loading…</p>
    {:else if indexReport?.items?.length}
      <ul>
        {#each indexReport.items.slice(0, 5) as it}
          <li>
            <span class="idx-l">
              <b class="rank">#{it.rank}</b>
              {#if it.change > 0}<span class="up small">▲{it.change}</span>{:else if it.change < 0}<span class="down small">▼{Math.abs(it.change)}</span>{:else}<span class="muted small">–</span>{/if}
              <a href="/p/{it.slug}">{it.name}</a>
            </span>
            <span class="num"><b>{it.share > 0 ? pct(it.share) : '–'}</b> <span class="muted small">({it.gain >= 0 ? '+' : '−'}{short(Math.abs(it.gain))})</span></span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted small empty">No data yet.</p>
    {/if}
  </div>
  <div class="card hl">
    <h3>Grew most last 7 days</h3>
    {#if highlightsLoading}
      <p class="muted small empty">Loading…</p>
    {:else if highlights?.growing?.length}
      <ul>
        {#each highlights.growing as it}
          <li>
            <a href="/p/{it.slug}">{it.name}</a>
            <span class="num"><b class="add">+{short(it.value)}</b> <span class="muted small">({num(it.commits)} commits)</span></span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted small empty">No data yet.</p>
    {/if}
  </div>
  <div class="card hl">
    <h3>Most active last 7 days</h3>
    {#if highlightsLoading}
      <p class="muted small empty">Loading…</p>
    {:else if highlights?.active?.length}
      <ul>
        {#each highlights.active as it}
          <li>
            <a href="/p/{it.slug}">{it.name}</a>
            <span class="num"><b>{num(it.commits)}</b> <span class="muted small">commits ({it.extra >= 0 ? '+' : '−'}{short(Math.abs(it.extra))})</span></span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted small empty">No data yet.</p>
    {/if}
  </div>
  <div class="card hl">
    <h3>Highest test share</h3>
    {#if highlightsLoading}
      <p class="muted small empty">Loading…</p>
    {:else if highlights?.tested?.length}
      <ul>
        {#each highlights.tested as it}
          <li>
            <a href="/p/{it.slug}">{it.name}</a>
            <span class="num"><b>{pct(it.value)}</b> <span class="muted small">({short(it.commits)} test lines)</span></span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted small empty">No data yet.</p>
    {/if}
  </div>
  <div class="card hl">
    <div class="hl-head">
      <h3>AI tools used</h3>
      <a class="small" href="/ai">complete list</a>
    </div>
    {#if globalAILoading}
      <p class="muted small empty">Loading…</p>
    {:else if globalAI?.tools?.length}
      <ul>
        {#each globalAI.tools.slice(0, 5) as t}
          <li>
            <span><b>{AI_NAME[t.tool] ?? t.tool}</b> <span class="muted small">({num(t.projects)} repos)</span></span>
            <span class="num"><b>{short(t.added)}</b> <span class="muted small">({num(t.commits)} commits)</span></span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted small empty">No data yet.</p>
    {/if}
  </div>
  <div class="card hl">
    <h3>AI-assisted (last 30 days)</h3>
    {#if highlightsLoading}
      <p class="muted small empty">Loading…</p>
    {:else if highlights?.ai?.length}
      <ul>
        {#each highlights.ai as it}
          <li>
            <a href="/p/{it.slug}">{it.name}</a>
            <span class="num"><b>{pct(it.value)}</b> <span class="muted small">({num(it.commits)}/{num(it.extra)})</span></span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="muted small empty">No data yet.</p>
    {/if}
  </div>
</section>

<h2>Projects</h2>
<div class="card">
  <table>
    <thead>
      <tr><th>Project</th><th class="num" title="Without comments and blank lines">Code (latest)</th><th class="num" title="Code + comments + blank lines">Total lines</th><th class="num">Comments</th><th class="num">Files</th><th>As of</th><th class="num">Snapshots</th></tr>
    </thead>
    <tbody>
      {#each projects as p}
        <tr>
          <td><a href="/p/{p.slug}">{p.name}</a><div class="muted small">{p.description}</div></td>
          <td class="num">{num(p.latest.code)}</td>
          <td class="num">{num(metricOf(p.latest, 'lines'))}</td>
          <td class="num">{num(p.latest.comment)}</td>
          <td class="num">{num(p.latest.files)}</td>
          <td>{day(p.latest_at)}</td>
          <td class="num">{num(p.done)} / {num(p.snapshots)}</td>
        </tr>
      {:else}
        <tr><td colspan="7" class="muted">{projectsLoading ? 'Loading…' : 'No projects yet.'}</td></tr>
      {/each}
    </tbody>
  </table>
</div>

<style>
  h1 { margin: 0 0 4px; font-size: 24px; }
  h2 { font-size: 16px; margin: 28px 0 10px; }
  .submit p { margin: 0 0 14px; }
  form { display: flex; gap: 8px; }
  input {
    flex: 1; font: inherit; padding: 8px 12px; border-radius: 7px;
    border: 1px solid var(--border); background: var(--surface-0); color: var(--text-primary);
  }
  .err { color: var(--danger); margin: 10px 0 0; }
  .hint { margin: 10px 0 0; }
  .small { font-size: 12px; }
  .highlights {
    display: grid; grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 14px; margin-top: 20px;
  }
  .hl h3 { margin: 0 0 10px; font-size: 14px; font-weight: 600; }
  .hl-head { display: flex; justify-content: space-between; align-items: baseline; gap: 8px; margin-bottom: 10px; }
  .hl-head h3 { margin: 0; }
  .idx-l { display: flex; align-items: baseline; gap: 6px; min-width: 0; }
  .rank { font-variant-numeric: tabular-nums; }
  .up { color: var(--diff-add, #1a7f37); font-weight: 600; }
  .down { color: var(--danger, #b71c1c); font-weight: 600; }
  .hl ul { list-style: none; margin: 0; padding: 0; }
  .hl li {
    display: flex; justify-content: space-between; align-items: baseline; gap: 10px;
    padding: 5px 0; border-top: 1px solid var(--border); font-size: 13px;
  }
  .hl li:first-child { border-top: 0; padding-top: 0; }
  .hl li:last-child { padding-bottom: 0; }
  .hl a { font-weight: 500; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .hl span.num { white-space: nowrap; }
  .add { color: var(--diff-add, #1a7f37); }
  .empty { margin: 0; }
</style>
