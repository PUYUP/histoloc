<script>
  import { num } from './fmt.js';
  import { dateTicks } from './ticks.js';

  /**
   * Monthly share of newly written lines changed or removed within 2 and 4 weeks.
   * months: [{at, written, weeks2?, weeks4?}] in chronological order.
   */
  let { months = [], height = 220 } = $props();

  const M = { top: 10, right: 14, bottom: 28, left: 48 };
  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  let W = $state(800);
  let hover = $state(null);

  let ts = $derived(months.map((m) => +new Date(m.at)));
  let maxVal = $derived(Math.max(0.1, ...months.flatMap((m) => [m.weeks2 ?? 0, m.weeks4 ?? 0])));
  let top = $derived(maxVal <= 0.25 ? 0.25 : maxVal <= 0.5 ? 0.5 : maxVal <= 0.75 ? 0.75 : 1);
  let step = $derived(top <= 0.25 ? 0.05 : top <= 0.5 ? 0.1 : 0.25);
  let yTicks = $derived(Array.from({ length: Math.round(top / step) + 1 }, (_, i) => i * step));

  let iw = $derived(Math.max(100, W - M.left - M.right));
  let ih = $derived(height - M.top - M.bottom);
  const x = (t) => M.left + (ts.length > 1 ? ((t - ts[0]) / (ts.at(-1) - ts[0])) * iw : iw / 2);
  const y = (v) => M.top + ih - (v / top) * ih;
  let xTicks = $derived(ts.length ? dateTicks(ts[0], ts.at(-1), iw) : []);

  function linePath(key) {
    let d = '';
    let open = false;
    for (let i = 0; i < months.length; i++) {
      const v = months[i][key];
      if (v === null || v === undefined) {
        open = false;
        continue;
      }
      d += `${open ? 'L' : 'M'}${x(ts[i]).toFixed(1)},${y(v).toFixed(1)}`;
      open = true;
    }
    return d;
  }

  function monthLabel(t) {
    const d = new Date(t);
    return `${MON[d.getUTCMonth()]} ${d.getUTCFullYear()}`;
  }

  function onMove(e) {
    if (!ts.length) return;
    const r = e.currentTarget.ownerSVGElement.getBoundingClientRect();
    const t = ts[0] + ((e.clientX - r.left - M.left) / iw) * (ts.at(-1) - ts[0]);
    let best = 0;
    ts.forEach((v, i) => { if (Math.abs(v - t) < Math.abs(ts[best] - t)) best = i; });
    hover = best;
  }

  const pct = (v, d = 1) => (v === null || v === undefined ? '–' : `${(100 * v).toFixed(d)}%`);
  let tip = $derived(hover !== null && months[hover] ? months[hover] : null);
</script>

<div class="chart" bind:clientWidth={W}>
  <div class="legend">
    <span><i style="background: var(--series-2)"></i>Within 2 weeks</span>
    <span><i style="background: var(--series-1)"></i>Within 4 weeks</span>
  </div>
  <svg width={W} {height} role="img" aria-label="Share of new lines changed or removed within 2 and 4 weeks, per month">
    {#each yTicks as v}
      <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class={v === 0 ? 'zero' : 'grid'} />
      <text x={M.left - 8} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">{Math.round(v * 100)}%</text>
    {/each}
    {#each xTicks as tk}<text x={x(tk.t)} y={height - 8} class="axis" text-anchor="middle">{tk.label}</text>{/each}

    <path d={linePath('weeks4')} class="line" style="stroke: var(--series-1)" />
    <path d={linePath('weeks2')} class="line" style="stroke: var(--series-2)" />

    {#if months.length === 1}
      {#if months[0].weeks4 != null}<circle cx={x(ts[0])} cy={y(months[0].weeks4)} r="3.5" style="fill: var(--series-1)" />{/if}
      {#if months[0].weeks2 != null}<circle cx={x(ts[0])} cy={y(months[0].weeks2)} r="3.5" style="fill: var(--series-2)" />{/if}
    {/if}

    {#if tip}
      <line x1={x(ts[hover])} x2={x(ts[hover])} y1={M.top} y2={M.top + ih} class="cross" />
      {#if tip.weeks4 != null}<circle cx={x(ts[hover])} cy={y(tip.weeks4)} r="4" class="dot" style="fill: var(--series-1)" />{/if}
      {#if tip.weeks2 != null}<circle cx={x(ts[hover])} cy={y(tip.weeks2)} r="4" class="dot" style="fill: var(--series-2)" />{/if}
    {/if}

    <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" role="presentation" onmousemove={onMove} onmouseleave={() => (hover = null)} />
  </svg>
  {#if tip}
    <div class="tip" style="left: {x(ts[hover]) > W / 2 ? x(ts[hover]) - 224 : x(ts[hover]) + 12}px">
      <div class="tip-h">{monthLabel(ts[hover])}</div>
      <div class="row">New lines<b class="num">{num(tip.written)}</b></div>
      <div class="row"><i style="background: var(--series-2)"></i>Within 2 weeks<b class="num">{pct(tip.weeks2)}</b></div>
      <div class="row"><i style="background: var(--series-1)"></i>Within 4 weeks<b class="num">{pct(tip.weeks4)}</b></div>
    </div>
  {/if}
</div>

<style>
  .chart { position: relative; margin-bottom: 14px; }
  .legend { display: flex; gap: 16px; font-size: 12px; color: var(--text-secondary); margin: 4px 0 6px; }
  .legend span { display: inline-flex; align-items: center; gap: 6px; }
  .grid { stroke: var(--grid); stroke-width: 1; }
  .zero { stroke: var(--border); stroke-width: 1; }
  .axis { fill: var(--text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
  .line { fill: none; stroke-width: 2; stroke-linejoin: round; stroke-linecap: round; }
  .cross { stroke: var(--text-primary); stroke-width: 1; }
  .dot { stroke: var(--surface-1); stroke-width: 1.5; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; flex: none; }
  .tip {
    position: absolute; top: 34px; width: 210px; pointer-events: none; z-index: 1;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 4px; }
  .row { display: flex; align-items: center; gap: 6px; padding: 1px 0; }
  .row b { margin-left: auto; font-weight: 600; }
</style>
