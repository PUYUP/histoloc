<script>
  import { num, short, day } from './fmt.js';
  import { dateTicks, niceScale } from './ticks.js';

  /**
   * times: dates; series: [{label, color, values: one per time}], bottom first. percent draws shares.
   * rows: how many series the tooltip lists, from the top down; the others are summed up as `rest`.
   */
  let { times = [], series = [], percent = false, label = '', rows = 8, rest = 'others', height = 300 } = $props();

  const M = { top: 10, right: 14, bottom: 28, left: 56 };
  let W = $state(800);
  let hover = $state(null);
  let ts = $derived(times.map((t) => +new Date(t)));
  let totals = $derived(ts.map((_, i) => series.reduce((s, r) => s + Math.max(0, r.values[i]), 0)));
  let stacks = $derived(ts.map((_, i) => {
    let s = 0;
    const f = percent ? 100 / (totals[i] || 1) : 1;
    return [0, ...series.map((r) => (s += Math.max(0, r.values[i]) * f))];
  }));
  let scale = $derived(percent ? { top: 100, step: 25 } : niceScale(Math.max(1, ...totals)));
  let iw = $derived(Math.max(100, W - M.left - M.right));
  let ih = $derived(height - M.top - M.bottom);
  const x = (t) => M.left + (ts.length > 1 ? ((t - ts[0]) / (ts.at(-1) - ts[0])) * iw : iw / 2);
  const y = (v) => M.top + ih - (v / scale.top) * ih;
  let yTicks = $derived(Array.from({ length: Math.round(scale.top / scale.step) + 1 }, (_, i) => i * scale.step));
  let xTicks = $derived(dateTicks(ts[0], ts.at(-1), iw));
  const area = (c) =>
    stacks.map((s, i) => `${i ? 'L' : 'M'}${x(ts[i]).toFixed(1)},${y(s[c + 1]).toFixed(1)}`).join('') +
    stacks.map((s, i) => `L${x(ts[i]).toFixed(1)},${y(s[c]).toFixed(1)}`).reverse().join('') + 'Z';
  function onMove(e) {
    const r = e.currentTarget.ownerSVGElement.getBoundingClientRect();
    const t = ts[0] + ((e.clientX - r.left - M.left) / iw) * (ts.at(-1) - ts[0]);
    let best = 0;
    ts.forEach((v, i) => { if (Math.abs(v - t) < Math.abs(ts[best] - t)) best = i; });
    hover = best;
  }
  let tip = $derived.by(() => {
    if (hover === null || !ts[hover]) return null;
    const all = series.map((r) => ({ ...r, v: r.values[hover] })).filter((r) => r.v > 0).reverse();
    return { rows: all.slice(0, rows), rest: all.slice(rows).reduce((s, r) => s + r.v, 0), total: totals[hover] };
  });
  const show = (v) => (percent && tip.total ? `${num(v)} · ${((100 * v) / tip.total).toFixed(0)}%` : num(v));
</script>

<div class="chart" bind:clientWidth={W}>
  <svg width={W} {height} role="img" aria-label={label}>
    {#each yTicks as v}
      <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class="grid" />
      <text x={M.left - 8} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">{percent ? `${v}%` : short(v)}</text>
    {/each}
    {#each xTicks as tk}<text x={x(tk.t)} y={height - 8} class="axis" text-anchor="middle">{tk.label}</text>{/each}
    {#each series as s, i}<path d={area(i)} class="layer" style="fill: {s.color}" />{/each}
    {#if tip}<line x1={x(ts[hover])} x2={x(ts[hover])} y1={M.top} y2={M.top + ih} class="cross" />{/if}
    <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" role="presentation" onmousemove={onMove} onmouseleave={() => (hover = null)} />
  </svg>
  {#if tip}
    <div class="tip" style="left: {x(ts[hover]) > W / 2 ? x(ts[hover]) - 226 : x(ts[hover]) + 12}px">
      <div class="tip-h">{day(ts[hover])}</div>
      {#each tip.rows as r}<div class="row"><i style="background: {r.color}"></i>{r.label}<b class="num">{show(r.v)}</b></div>{/each}
      {#if tip.rest}<div class="row"><i></i>{rest}<b class="num">{show(tip.rest)}</b></div>{/if}
      <div class="row total">Total<b class="num">{num(tip.total)}</b></div>
    </div>
  {/if}
</div>

<style>
  .chart { position: relative; margin-bottom: 14px; }
  .grid { stroke: var(--grid); stroke-width: 1; }
  .axis { fill: var(--text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
  .layer { stroke: var(--surface-1); stroke-width: 1; stroke-linejoin: round; }
  .cross { stroke: var(--text-primary); stroke-width: 1; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; flex: none; }
  .tip {
    position: absolute; top: 16px; width: 212px; pointer-events: none; z-index: 1;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 4px; }
  .row { display: flex; align-items: center; gap: 6px; padding: 1px 0; }
  .row b { margin-left: auto; font-weight: 600; }
  .total { border-top: 1px solid var(--border); margin-top: 3px; padding-top: 3px; }
</style>
