<script>
  import { page } from '$app/state';
  import { api } from '$lib/api.js';
  import { day, num, short } from '$lib/fmt.js';
  import Delta from '$lib/Delta.svelte';

  let report = $state(null);
  let error = $state('');

  const pct = (v) => `${(100 * v).toFixed(1)}%`;

  $effect(() => {
    const slug = page.params.slug;
    report = null;
    error = '';
    api.org(slug).then((r) => (report = r)).catch((e) => (error = e.message));
  });
</script>

<svelte:head><title>{page.params.slug} · portfolio · histoloc</title></svelte:head>

<div class="head">
  <a href="/">← All projects</a>
  <h1>{page.params.slug}</h1>
  <p class="muted">Organization portfolio across tracked repositories</p>
</div>

{#if error}
  <p class="card err">{error}</p>
{:else if !report}
  <p class="muted">Loading…</p>
{:else if !report.projects.length}
  <p class="card muted">No listed projects found under <code>{report.org}</code>.</p>
{:else}
  <div class="card facts">
    <div><div class="big">{num(report.totals.projects)}</div><div class="muted small">repositories</div></div>
    <div><div class="big">{short(report.totals.code)}</div><div class="muted small">total lines of code</div></div>
    <div><div class="big">{pct(report.totals.test_share)}</div><div class="muted small">test share ({short(report.totals.tests)})</div></div>
    <div><div class="big">{num(report.totals.commits_30d)}</div><div class="muted small">commits (30d)</div></div>
    <div><div class="big"><Delta v={report.totals.net_30d} kind="net" /></div><div class="muted small">net code (30d)</div></div>
  </div>

  <h2>Repositories</h2>
  <div class="card">
    <table>
      <thead>
        <tr>
          <th>Project</th>
          <th class="num">Code</th>
          <th class="num">Test share</th>
          <th class="num">Commits (30d)</th>
          <th class="num">Net (30d)</th>
          <th>As of</th>
          <th></th>
        </tr>
      </thead>
      <tbody>
        {#each report.projects as p}
          <tr>
            <td><a href="/p/{p.slug}">{p.name}</a><div class="muted small">{p.description || p.slug}</div></td>
            <td class="num">{num(p.code)}</td>
            <td class="num">{pct(p.test_share)}</td>
            <td class="num">{num(p.commits_30d)}</td>
            <td class="num"><Delta v={p.net_30d} kind="net" /></td>
            <td>{p.latest_at ? day(p.latest_at) : '–'}</td>
            <td class="num"><a href="/report/{p.slug}">Report</a></td>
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
  .facts { display: flex; flex-wrap: wrap; gap: 16px 44px; margin-bottom: 20px; }
  .big { font-size: 24px; font-weight: 650; }
  .small { font-size: 12px; }
  h2 { font-size: 16px; margin: 20px 0 10px; }
  .err { color: var(--danger); }
</style>
