<script>
  import StackedArea from './StackedArea.svelte';
  import { api } from './api.js';
  import { num } from './fmt.js';

  let { pid } = $props();
  let own = $state(true);
  let percent = $state(true);
  let all = $state(false);
  let report = $state(null);

  $effect(() => {
    const [p, o] = [pid, own];
    api.languages(p, o ? 'own' : 'all').then((r) => { if (p === pid && o === own) report = r; }).catch(() => {});
  });

  // the five most important have the series colours in their checked order, the rest is grey
  let series = $derived.by(() => {
    if (!report) return [];
    const s = report.languages.map((l, i) => ({ label: l, color: `var(--series-${i + 1})`, values: report.points.map((p) => p.lines[i]) }));
    const other = report.points.map((p) => p.lines[report.languages.length]);
    return other.some((v) => v > 0) ? [...s, { label: 'Other', color: 'var(--text-secondary)', values: other }] : s;
  });
  let total = $derived((report?.today ?? []).reduce((s, l) => s + l.lines, 0));
  let before = $derived((report?.today ?? []).some((l) => l.year_ago !== null));
  const delta = (l) => (l.year_ago === null ? '–' : l.year_ago === 0 ? 'new' : `${l.lines < l.year_ago ? '−' : '+'}${Math.abs((100 * (l.lines - l.year_ago)) / l.year_ago).toFixed(0)}%`);
</script>

{#if !report}
  <p class="muted none">Loading…</p>
{:else if !report.points.length}
  <p class="muted none">No scanned snapshots yet.</p>
{:else}
  <div class="controls">
    <div class="seg" role="group" aria-label="unit">
      <button class:on={percent} onclick={() => (percent = true)}>Share</button>
      <button class:on={!percent} onclick={() => (percent = false)}>Lines</button>
    </div>
    <div class="seg" role="group" aria-label="code">
      <button class:on={own} onclick={() => (own = true)}>Source + tests</button>
      <button class:on={!own} onclick={() => (own = false)}>All code</button>
    </div>
  </div>
  <div class="legend">{#each series as s}<span><i style="background: {s.color}"></i>{s.label}</span>{/each}</div>
  <StackedArea times={report.points.map((p) => p.at)} {series} {percent} label="Code by language over time; the table below has today's numbers" />
  <div class="wide"><table>
    <thead><tr><th>Language</th><th class="num">Lines of code</th><th class="num">Share</th>{#if before}<th class="num">In 12 months</th>{/if}</tr></thead>
    <tbody>
      {#each all ? report.today : report.today.slice(0, 8) as l}
        <tr><td>{l.language}</td><td class="num">{num(l.lines)}</td><td class="num">{((100 * l.lines) / total).toFixed(1)}%</td>{#if before}<td class="num">{delta(l)}</td>{/if}</tr>
      {/each}
    </tbody>
  </table></div>
  {#if report.today.length > 8}<button class="more" onclick={() => (all = !all)}>{all ? 'Show fewer' : `Show all ${report.today.length} languages`}</button>{/if}
{/if}

<style>
  .wide { overflow-x: auto; }
  .none { margin: 0; }
  .controls { display: flex; gap: 12px; flex-wrap: wrap; margin-bottom: 12px; }
  .legend { display: flex; gap: 16px; flex-wrap: wrap; font-size: 13px; margin-bottom: 6px; }
  .legend span { display: inline-flex; align-items: center; gap: 6px; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; }
  .seg { display: inline-flex; }
  .seg button { border-radius: 0; margin-left: -1px; padding: 5px 11px; font-size: 13px; }
  .seg button:first-child { border-radius: 7px 0 0 7px; }
  .seg button:last-child { border-radius: 0 7px 7px 0; }
  .seg button.on { background: var(--text-primary); color: var(--surface-1); border-color: var(--text-primary); }
  .more { margin-top: 12px; font-size: 13px; padding: 5px 12px; }
</style>
