<script>
  import { num, short, day } from './fmt.js';
  import { dateTicks, niceScale } from './ticks.js';

  let { report, multi = false } = $props();

  const pct = (v, d = 0) => (v === null || v === undefined ? '–' : `${(100 * v).toFixed(d)}%`);
  const AGE = { 7: '1 week', 30: '30 days', 90: '90 days', 180: '6 months', 365: '1 year', 730: '2 years', 1825: '5 years', 3650: '10 years' };

  // ages anything can be said about; the table keeps at most five
  let known = $derived((report?.ages ?? []).map((a, i) => ({ a, i })).filter(({ i }) => report.alive[i] !== null));
  let cols = $derived(known.length > 5 ? known.filter(({ a }) => a >= 30).slice(-5) : known);
  let long = $derived(known.filter(({ a }) => a <= 365).at(-1));

  let most = $derived((report?.cohorts ?? []).reduce((m, c) => (!m || c.today > m.today ? c : m), null));

  // ---- layers: an ordered scale, one hue from light (old) to dark (new)
  const H = 300, M = { top: 10, right: 14, bottom: 28, left: 56 };
  let W = $state(800);
  let hover = $state(null);
  let layers = $derived(report?.layers ?? []);
  let n = $derived(report?.cohorts.length ?? 0);
  const LOW = [132, 185, 249], HIGH = [15, 74, 150]; // both readable on light and dark ground
  const tint = (i) => `rgb(${LOW.map((l, c) => Math.round(l + (HIGH[c] - l) * (n > 1 ? i / (n - 1) : 1))).join(' ')})`;
  let times = $derived(layers.map((l) => +new Date(l.at)));
  let stacks = $derived(layers.map((l) => { let s = 0; return [0, ...l.lines.map((v) => (s += Math.max(0, v)))]; }));
  let scale = $derived(niceScale(Math.max(1, ...stacks.map((s) => s.at(-1)))));
  let iw = $derived(Math.max(100, W - M.left - M.right));
  const ih = H - M.top - M.bottom;
  const x = (t) => M.left + (times.length > 1 ? ((t - times[0]) / (times.at(-1) - times[0])) * iw : iw / 2);
  const y = (v) => M.top + ih - (v / scale.top) * ih;
  let yTicks = $derived(Array.from({ length: Math.round(scale.top / scale.step) + 1 }, (_, i) => i * scale.step));
  let xTicks = $derived(dateTicks(times[0], times.at(-1), iw));
  const area = (c) =>
    stacks.map((s, i) => `${i ? 'L' : 'M'}${x(times[i]).toFixed(1)},${y(s[c + 1]).toFixed(1)}`).join('') +
    stacks.map((s, i) => `L${x(times[i]).toFixed(1)},${y(s[c]).toFixed(1)}`).reverse().join('') + 'Z';
  function onMove(e) {
    const r = e.currentTarget.ownerSVGElement.getBoundingClientRect();
    const t = times[0] + ((e.clientX - r.left - M.left) / iw) * (times.at(-1) - times[0]);
    let best = 0;
    times.forEach((v, i) => { if (Math.abs(v - t) < Math.abs(times[best] - t)) best = i; });
    hover = best;
  }
  // in the tooltip: newest first, the many small old ones together
  let tip = $derived.by(() => {
    if (hover === null || !layers[hover]) return null;
    const total = stacks[hover].at(-1);
    const all = report.cohorts.map((c, i) => ({ label: c.label, i, v: layers[hover].lines[i] })).filter((r) => r.v > 0).reverse();
    const rows = all.slice(0, 8), rest = all.slice(8).reduce((s, r) => s + r.v, 0);
    return { total, rows, rest };
  });

  // ---- comparison
  let cmp = $derived.by(() => {
    const c = report?.ai;
    if (!c) return null;
    const rows = report.ages.map((a, i) => ({ a, i })).filter(({ i }) => c.with.alive[i] !== null && c.others.alive[i] !== null && c.with.low[i] !== null && c.others.low[i] !== null);
    if (!rows.length) return null;
    const { i, a } = rows.at(-1);
    const verdict = c.with.low[i] > c.others.high[i] ? `Lines of commits crediting AI lasted longer: after ${AGE[a]} more of them are still there.`
      : c.with.high[i] < c.others.low[i] ? `Lines of commits crediting AI were replaced sooner: after ${AGE[a]} fewer of them are still there.`
      : `No clear difference after ${AGE[a]}: the ranges overlap.`;
    return { rows, verdict, since: c.since, with: c.with, others: c.others };
  });
</script>

{#snippet range(g, i, color)}
  <div class="range" title="95% range: {pct(g.low[i])} to {pct(g.high[i])}">
    <div class="track">
      <div class="ci" style="left: {100 * g.low[i]}%; width: {Math.max(0.5, 100 * (g.high[i] - g.low[i]))}%; background: {color}"></div>
      <div class="pt" style="left: {100 * g.alive[i]}%; background: {color}"></div>
    </div>
    <span class="num"><b>{pct(g.alive[i])}</b> <span class="muted">{pct(g.low[i])}–{pct(g.high[i])}</span></span>
  </div>
{/snippet}

{#if !report}
  <p class="muted none">Loading…</p>
{:else if !report.series.length || !n}
  <p class="muted none">Not computed yet. It is available for whole repositories with up to 100,000 commits.</p>
{:else}
  <div class="facts">
    {#if long}<div><div class="big">{pct(report.alive[long.i])}</div><div class="muted small">of lines are still there<br />after {AGE[long.a]}</div></div>{/if}
    <div><div class="big">{pct(report.today / report.written)}</div><div class="muted small">of all lines ever written are in the<br />code today: {short(report.today)} of {short(report.written)}</div></div>
    {#if most && n > 1}<div><div class="big">{most.label}</div><div class="muted small">gave the most of today's code:<br />{pct(most.today / report.today)} of it</div></div>{/if}
  </div>

  <div class="title">When today's code was written</div>
  <div class="chart" bind:clientWidth={W}>
    <svg width={W} height={H} role="img" aria-label="Lines of code over time by when they were written; the table below has the numbers">
      {#each yTicks as v}
        <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class="grid" />
        <text x={M.left - 8} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">{short(v)}</text>
      {/each}
      {#each xTicks as tk}<text x={x(tk.t)} y={H - 8} class="axis" text-anchor="middle">{tk.label}</text>{/each}
      {#each report.cohorts as c, i}<path d={area(i)} class="layer" style="fill: {tint(i)}" />{/each}
      {#if tip}<line x1={x(times[hover])} x2={x(times[hover])} y1={M.top} y2={M.top + ih} class="cross" />{/if}
      <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" role="presentation" onmousemove={onMove} onmouseleave={() => (hover = null)} />
    </svg>
    {#if tip}
      <div class="tip" style="left: {x(times[hover]) > W / 2 ? x(times[hover]) - 196 : x(times[hover]) + 12}px">
        <div class="tip-h">{day(layers[hover].at)}</div>
        {#each tip.rows as r}<div class="row"><i style="background: {tint(r.i)}"></i>{r.label}<b class="num">{num(r.v)}</b></div>{/each}
        {#if tip.rest}<div class="row"><i></i>older<b class="num">{num(tip.rest)}</b></div>{/if}
        <div class="row total">Total<b class="num">{num(tip.total)}</b></div>
      </div>
    {/if}
  </div>

  <div class="scroll">
    <table>
      <thead><tr><th>Written in</th><th class="num">Lines</th><th class="num">In the code today</th>{#each cols as c}<th class="num">After {AGE[c.a]}</th>{/each}</tr></thead>
      <tbody>
        {#each report.cohorts.map((c, i) => ({ ...c, i })).reverse() as c}
          <tr>
            <td class="nowrap"><i style="background: {tint(c.i)}"></i> {c.label}</td>
            <td class="num">{num(c.written)}</td>
            <td class="num">{num(c.today)} <span class="muted">{pct(c.today / c.written)}</span></td>
            {#each cols as k}<td class="num">{pct(c.alive[k.i])}</td>{/each}
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  {#if cmp}
    <div class="title ai">Do lines of commits crediting AI last as long?</div>
    <p class="verdict">{cmp.verdict}</p>
    <table class="cmp">
      <thead><tr><th>Still there after</th><th>Commits crediting AI <span class="muted">({num(cmp.with.commits)})</span></th><th>Other commits <span class="muted">({num(cmp.others.commits)})</span></th></tr></thead>
      <tbody>
        {#each cmp.rows as r}
          <tr><td class="nowrap">{AGE[r.a]}</td><td>{@render range(cmp.with, r.i, 'var(--series-1)')}</td><td>{@render range(cmp.others, r.i, 'var(--series-2)')}</td></tr>
        {/each}
      </tbody>
    </table>
    <p class="muted small note">
      Commits since {day(cmp.since)}, the first one crediting a tool; merges and bots left out. The bars are 95% ranges. This compares what commits say, not who typed:
      other commits may have used AI too, and the two groups may do different kinds of work.
    </p>
  {/if}

  <p class="muted small note">
    Source and test lines, with comments and blank lines, followed through every commit{#if multi}{' '}of {report.series.join(' and ')}{/if} up to {day(report.until)}. Renamed files keep their lines. A line that is changed, even slightly,
    or moved to another file counts as gone and written anew. Code that stays is not better code: it may be stable, or nobody dares to touch it.
  </p>
{/if}

<style>
  .facts { display: flex; flex-wrap: wrap; gap: 12px 48px; margin-bottom: 18px; }
  .big { font-size: 24px; font-weight: 650; }
  .small { font-size: 12px; }
  .none { margin: 0; }
  .note { margin: 14px 0 0; }
  .title { font-size: 13px; font-weight: 600; margin-bottom: 4px; }
  .ai { margin-top: 26px; font-size: 15px; }
  .verdict { margin: 2px 0 10px; }
  .chart { position: relative; margin-bottom: 14px; }
  .grid { stroke: var(--grid); stroke-width: 1; }
  .axis { fill: var(--text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
  .layer { stroke: var(--surface-1); stroke-width: 1; stroke-linejoin: round; }
  .cross { stroke: var(--text-primary); stroke-width: 1; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; flex: none; }
  .tip {
    position: absolute; top: 16px; width: 182px; pointer-events: none; z-index: 1;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 4px; }
  .row { display: flex; align-items: center; gap: 6px; padding: 1px 0; }
  .row b { margin-left: auto; font-weight: 600; }
  .total { border-top: 1px solid var(--border); margin-top: 3px; padding-top: 3px; }
  .scroll { overflow: auto; max-height: 420px; }
  .cmp { max-width: 820px; }
  .range { display: flex; align-items: center; gap: 12px; white-space: nowrap; }
  .track { position: relative; flex: 1; min-width: 90px; height: 10px; border-radius: 5px; background: var(--grid); }
  .ci { position: absolute; top: 0; height: 100%; border-radius: 5px; opacity: .4; }
  .pt { position: absolute; top: -1px; width: 4px; height: 12px; margin-left: -2px; border-radius: 2px; }
</style>
