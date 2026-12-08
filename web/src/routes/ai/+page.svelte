<script>
  import { api } from '$lib/api.js';
  import { day, num, short } from '$lib/fmt.js';
  import BarChart from '$lib/BarChart.svelte';

  const TOOL = {
    claude: 'Claude',
    amp: 'Amp',
    cursor: 'Cursor',
    copilot: 'GitHub Copilot',
    codex: 'Codex',
    gemini: 'Gemini',
    'google-agent': 'Google Agent',
    devin: 'Devin',
    jules: 'Jules',
    openhands: 'OpenHands',
    aider: 'Aider',
    droid: 'Droid',
    sweep: 'Sweep',
    other: 'Other AI'
  };
  const labelOf = (t) => TOOL[t] ?? t;

  let report = $state(null);
  let loading = $state(true);
  let error = $state('');

  $effect(() => {
    api.globalAI().then((r) => (report = r)).catch((e) => (error = e.message)).finally(() => (loading = false));
  });

  let projectBars = $derived((report?.monthly ?? []).map((m) => ({
    at: m.at, value: m.projects, extra: `${num(m.commits)} AI commits`
  })));
  let locBars = $derived((report?.monthly ?? []).map((m) => ({
    at: m.at, value: m.added, extra: `${num(m.commits)} AI commits`
  })));
</script>

<svelte:head><title>AI Tools · histoloc</title></svelte:head>

<div class="head">
  <a href="/">← All projects</a>
  <h1>AI Tools Across Tracked Projects</h1>
  <p class="muted">Commits crediting an AI tool (author, co-author, or trailer) and lines added in those commits (excluding docs).</p>
</div>

{#if error}
  <p class="card err">{error}</p>
{:else if loading}
  <p class="muted">Loading…</p>
{:else if !report?.totals?.commits}
  <p class="card muted">No AI-credited commits found yet.</p>
{:else}
  <div class="card facts">
    <div><div class="big">{num(report.totals.projects)}</div><div class="muted small">projects crediting AI</div></div>
    <div><div class="big">{num(report.totals.commits)}</div><div class="muted small">AI-credited commits</div></div>
    <div><div class="big">{short(report.totals.added)}</div><div class="muted small">LOC added in AI commits</div></div>
  </div>

  <div class="card charts">
    <div class="multiples">
      <BarChart buckets={projectBars} bucket="month" title="Projects crediting AI (per month)" unit="projects" />
      <BarChart buckets={locBars} bucket="month" title="LOC added in AI-credited commits (per month)" unit="lines" />
    </div>
  </div>

  <h2>Tools</h2>
  <div class="card">
    <table>
      <thead>
        <tr>
          <th>Tool</th>
          <th class="num">Projects</th>
          <th class="num">Commits</th>
          <th class="num">LOC added</th>
          <th>First seen</th>
          <th>Last seen</th>
        </tr>
      </thead>
      <tbody>
        {#each report.tools as t}
          <tr>
            <td><b>{labelOf(t.tool)}</b></td>
            <td class="num">{num(t.projects)}</td>
            <td class="num">{num(t.commits)}</td>
            <td class="num">{short(t.added)}</td>
            <td>{day(t.first)}</td>
            <td>{day(t.last)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<style>
  .head { margin-bottom: 18px; }
  .head h1 { margin: 6px 0 4px; font-size: 24px; }
  .head p { margin: 0; }
  .facts { display: flex; flex-wrap: wrap; gap: 16px 44px; margin-bottom: 16px; }
  .big { font-size: 24px; font-weight: 650; }
  .small { font-size: 12px; }
  .charts { margin-bottom: 20px; }
  .multiples { display: grid; grid-template-columns: repeat(auto-fit, minmax(300px, 1fr)); gap: 18px; }
  h2 { font-size: 16px; margin: 20px 0 10px; }
  .err { color: var(--danger); }
</style>
