<script>
  import { num, day } from './fmt.js';
  import { ageTicks, dateTicks, niceScale } from './ticks.js';

  /** timelines: up to three {name, slug, points: [{at, code, src, tests}]}; metric: 'code' | 'own' (source + tests) */
  let { timelines = [], metric = 'code', fromStart = false, height = 400, lang = 'en' } = $props();

  let H = $derived(height);
  const M = { top: 14, right: 150, bottom: 30, left: 56 };
  const DAY = 86400000;
  const short = (n) => new Intl.NumberFormat(lang, { notation: 'compact', maximumFractionDigits: 1 }).format(n);
  let W = $state(800);
  let hover = $state(null); // position on the x axis

  const val = (p) => (metric === 'own' ? p.src + p.tests : p.code);
  // colour follows the place in the list, so the line of a project never changes colour while filtering
  let lines = $derived(
    timelines.map((t, i) => {
      const first = t.points.length ? +new Date(t.points[0].at) : 0;
      return { name: t.name, color: `var(--series-${i + 1})`, pts: t.points.map((p) => ({ x: +new Date(p.at) - (fromStart ? first : 0), at: p.at, v: val(p) })) };
    }).filter((l) => l.pts.length)
  );
  let all = $derived(lines.flatMap((l) => l.pts));
  let x0 = $derived(Math.min(...all.map((p) => p.x)));
  let x1 = $derived(Math.max(...all.map((p) => p.x)));
  let scale = $derived(niceScale(Math.max(1, ...all.map((p) => p.v))));
  let right = $derived(W < 620 ? 16 : M.right); // no room for names beside the lines: the legend has them
  let iw = $derived(Math.max(100, W - M.left - right));
  let ih = $derived(H - M.top - M.bottom);
  const x = (t) => M.left + (x1 === x0 ? iw / 2 : ((t - x0) / (x1 - x0)) * iw);
  const y = (v) => M.top + ih - (v / scale.top) * ih;
  let yTicks = $derived(Array.from({ length: Math.round(scale.top / scale.step) + 1 }, (_, i) => i * scale.step));
  let xTicks = $derived(fromStart ? ageTicks(x1 - x0, iw) : dateTicks(x0, x1, iw, lang));
  const path = (l) => l.pts.map((p, i) => `${i ? 'L' : 'M'}${x(p.x).toFixed(1)},${y(p.v).toFixed(1)}`).join('');

  // names beside the line ends, pushed apart where they would overlap
  let ends = $derived.by(() => {
    const e = lines.map((l) => ({ l, p: l.pts.at(-1), ly: y(l.pts.at(-1).v) })).sort((a, b) => a.ly - b.ly);
    for (let i = 1; i < e.length; i++) e[i].ly = Math.max(e[i].ly, e[i - 1].ly + 16);
    const over = e.length ? e.at(-1).ly - (M.top + ih) : 0;
    if (over > 0) for (let i = e.length - 1; i >= 0; i--) e[i].ly = Math.min(e[i].ly, M.top + ih - (e.length - 1 - i) * 16);
    return e;
  });
  const clip = (s) => (s.length > 18 ? s.slice(0, 17) + '…' : s);

  // the size each project had at the hovered moment: its last point before it
  let tip = $derived.by(() => {
    if (hover === null) return null;
    const rows = lines.map((l) => {
      let p = null;
      for (const q of l.pts) { if (q.x > hover) break; p = q; }
      if (p && fromStart && hover > l.pts.at(-1).x + DAY) p = null; // this old it is not yet
      return { l, p };
    });
    return { rows, title: fromStart ? `Day ${num(Math.floor(hover / DAY) + 1)}` : day(hover) };
  });
  function onMove(e) {
    const r = e.currentTarget.ownerSVGElement.getBoundingClientRect();
    const f = (e.clientX - r.left - M.left) / iw;
    hover = f < 0 || f > 1 ? null : x0 + f * (x1 - x0);
  }
</script>

<div class="chart" bind:clientWidth={W}>
  {#if lines.length > 1}
    <div class="legend" aria-label="legend">{#each lines as l}<span><i style="background: {l.color}"></i>{l.name}</span>{/each}</div>
  {/if}
  {#if !all.length}
    <p class="muted empty">No scanned snapshots yet.</p>
  {:else}
    <svg width={W} height={H} role="img" aria-label="Lines of code over time: {lines.map((l) => l.name).join(', ')}">
      {#each yTicks as v}
        <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class="grid" />
        <text x={M.left - 8} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">{short(v)}</text>
      {/each}
      {#each xTicks as tk}<text x={x(tk.t)} y={H - 8} class="axis" text-anchor="middle">{tk.label}</text>{/each}
      {#each lines as l}
        {#if l.pts.length === 1}<circle cx={x(l.pts[0].x)} cy={y(l.pts[0].v)} r="4" style="fill: {l.color}" />
        {:else}<path d={path(l)} class="line" style="stroke: {l.color}" />{/if}
      {/each}
      {#if W >= 620}
        {#each ends as e}
          <text x={x(e.p.x) + 8} y={e.ly} class="end" dominant-baseline="middle">{clip(e.l.name)} <tspan class="endv">{short(e.p.v)}</tspan></text>
        {/each}
      {/if}
      {#if tip}
        <line x1={x(hover)} x2={x(hover)} y1={M.top} y2={M.top + ih} class="cross" />
        {#each tip.rows as r}{#if r.p}<circle cx={x(hover)} cy={y(r.p.v)} r="4.5" class="dot" style="fill: {r.l.color}" />{/if}{/each}
      {/if}
      <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" role="presentation" onmousemove={onMove} onmouseleave={() => (hover = null)} />
    </svg>
    {#if tip}
      <div class="tip" style="left: {Math.max(0, Math.min(x(hover) + 14, W - 240))}px">
        <div class="tip-h">{tip.title}</div>
        {#each tip.rows as r}<div class="row"><i style="background: {r.l.color}"></i>{r.l.name}<b class="num">{r.p ? num(r.p.v) : '–'}</b></div>{/each}
      </div>
    {/if}
  {/if}
</div>

<style>
  .chart { position: relative; }
  .legend { display: flex; gap: 16px; flex-wrap: wrap; font-size: 13px; margin-bottom: 6px; }
  .legend span { display: inline-flex; align-items: center; gap: 6px; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; flex: none; }
  .grid { stroke: var(--grid); stroke-width: 1; }
  .axis { fill: var(--text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
  .line { fill: none; stroke-width: 2; stroke-linejoin: round; stroke-linecap: round; }
  .end { fill: var(--text-primary); font-size: 12px; paint-order: stroke; stroke: var(--surface-1); stroke-width: 4px; stroke-linejoin: round; }
  .endv { fill: var(--text-secondary); }
  .cross { stroke: var(--text-secondary); stroke-width: 1; }
  .dot { stroke: var(--surface-1); stroke-width: 2; }
  .empty { padding: 60px 0; text-align: center; }
  .tip {
    position: absolute; top: 44px; width: 220px; pointer-events: none;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 4px; }
  .row { display: flex; align-items: center; gap: 6px; padding: 1px 0; }
  .row b { margin-left: auto; padding-left: 8px; font-weight: 600; }
</style>
