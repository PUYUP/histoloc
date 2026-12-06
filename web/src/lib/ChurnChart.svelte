<script>
  import Delta from './Delta.svelte';
  import { num, short } from './fmt.js';
  import { barForKey } from './pick.js';

  /** buckets: [{at, commits, added, removed, net_code}] already summed over the chosen series.
   *  onpick(bucket, label): a period was clicked, or chosen with the arrows and Enter */
  let { buckets = [], bucket = 'month', netLabel = 'Net code', highlight = new Set(), onpick = () => {} } = $props();

  const H = 300;
  const M = { top: 14, right: 16, bottom: 30, left: 56 };
  let W = $state(800);
  let hover = $state(null);

  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  function label(t, long = false) {
    const d = new Date(t);
    const y = d.getUTCFullYear(), m = d.getUTCMonth();
    switch (bucket) {
      case 'day':
      case 'week': return `${d.getUTCDate()} ${MON[m]}${long ? ' ' + y : ''}`;
      case 'month': return long || m === 0 ? `${MON[m]} ${y}` : MON[m];
      case 'quarter': return `Q${Math.floor(m / 3) + 1} ${y}`;
      default: return `${y}`;
    }
  }

  let iw = $derived(Math.max(100, W - M.left - M.right));
  let ih = H - M.top - M.bottom;
  let n = $derived(buckets.length);
  let band = $derived(n ? iw / n : iw);
  let gap = $derived(band > 6 ? 2 : 0); // 2px surface gap between adjacent bars
  let bw = $derived(Math.max(1, band - gap));

  function nice(max) {
    if (max <= 0) return { top: 1, step: 1 };
    const step = 10 ** Math.floor(Math.log10(max / 3));
    const m = [1, 2, 2.5, 5, 10].find((f) => max / (step * f) <= 4) * step;
    return { top: Math.ceil(max / m) * m, step: m };
  }
  let up = $derived(nice(Math.max(1, ...buckets.map((b) => b.added), ...buckets.map((b) => b.net_code))));
  let down = $derived(nice(Math.max(1, ...buckets.map((b) => b.removed), ...buckets.map((b) => -b.net_code))));
  // one scale for both directions (same unit: lines), zero line where the two meet
  let step = $derived(Math.max(up.step, down.step));
  let top = $derived(Math.ceil(up.top / step) * step);
  let bottom = $derived(Math.ceil(down.top / step) * step);
  const y = (v) => M.top + ((top - v) / (top + bottom)) * ih;
  let ticks = $derived.by(() => {
    const t = [];
    for (let v = -bottom; v <= top + 1e-9; v += step) t.push(v);
    return t;
  });
  const bx = (i) => M.left + i * band + gap / 2;

  /** bar with a 4px rounded data-end, square at the zero baseline */
  function bar(x, w, y0, y1) {
    const h = Math.abs(y1 - y0);
    if (h < 0.5) return '';
    const r = Math.min(4, w / 2, h);
    const dir = y1 < y0 ? 1 : -1; // 1 = grows upward
    const ye = y1 + dir * r;
    return `M${x},${y0} L${x},${ye} Q${x},${y1} ${x + r},${y1} L${x + w - r},${y1} Q${x + w},${y1} ${x + w},${ye} L${x + w},${y0} Z`;
  }

  let netPath = $derived(
    buckets.map((b, i) => `${i ? 'L' : 'M'}${(bx(i) + bw / 2).toFixed(1)},${y(b.net_code).toFixed(1)}`).join('')
  );

  let labelEvery = $derived(Math.max(1, Math.ceil(70 / band)));

  function onMove(e) {
    const r = e.currentTarget.ownerSVGElement.getBoundingClientRect();
    const i = Math.floor((e.clientX - r.left - M.left) / band);
    hover = i >= 0 && i < n ? i : null;
  }
  const pick = () => {
    const b = buckets[hover];
    if (b?.commits) onpick(b, (bucket === 'week' ? 'week of ' : '') + label(b.at, true));
  };
  function onKey(e) {
    const to = barForKey(e.key, hover, n);
    if (to !== undefined) hover = to;
    else if (e.key === 'Enter' || e.key === ' ') pick();
    else return;
    e.preventDefault();
  }
</script>

<div class="chart" bind:clientWidth={W}>
  <div class="legend">
    <span><i style="background: var(--add)"></i>Lines added</span>
    <span><i style="background: var(--del)"></i>Lines removed</span>
    <span><i class="line"></i>{netLabel}</span>
    {#if bucket === 'week' && highlight.size}
      <span><i style="background: var(--series-3); opacity: 0.35"></i>Simplification week</span>
    {/if}
  </div>

  {#if n === 0}
    <p class="muted empty">No analysed commits yet.</p>
  {:else}
    <svg width={W} height={H} role="img" aria-label="Lines added and removed per {bucket}">
      {#each ticks as v}
        <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class={v === 0 ? 'zero' : 'grid'} />
        <text x={M.left - 8} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">
          {v > 0 ? '+' : v < 0 ? '−' : ''}{short(Math.abs(v))}
        </text>
      {/each}

      {#each buckets as b, i}
        {#if highlight.has(+new Date(b.at))}
          <rect x={bx(i)} y={M.top} width={Math.max(2, bw)} height={ih} style="fill: var(--series-3)" opacity="0.18" />
        {/if}
        <path d={bar(bx(i), bw, y(0), y(b.added))} style="fill: var(--add)" opacity={hover === null || hover === i ? 1 : 0.45} />
        <path d={bar(bx(i), bw, y(0), y(-b.removed))} style="fill: var(--del)" opacity={hover === null || hover === i ? 1 : 0.45} />
        {#if i % labelEvery === 0}
          <text x={bx(i) + bw / 2} y={H - 8} class="axis" text-anchor="middle">{label(b.at)}</text>
        {/if}
      {/each}

      <path d={netPath} class="net" />
      {#if hover !== null}
        <circle cx={bx(hover) + bw / 2} cy={y(buckets[hover].net_code)} r="4.5" class="net-dot" />
      {/if}

      <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" class="pick" role="slider" tabindex="0"
        aria-label="Code churn: arrow keys choose a period, Enter lists its commits"
        aria-valuemin="0" aria-valuemax={n - 1} aria-valuenow={hover ?? n - 1}
        aria-valuetext="{label(buckets[hover ?? n - 1].at, true)}: {num(buckets[hover ?? n - 1].commits)} commits, {num(buckets[hover ?? n - 1].added)} lines added, {num(buckets[hover ?? n - 1].removed)} removed"
        onmousemove={onMove} onmouseleave={() => (hover = null)} onblur={() => (hover = null)}
        onclick={(e) => { onMove(e); pick(); }} onkeydown={onKey} />
    </svg>

    {#if hover !== null}
      {@const b = buckets[hover]}
      <div class="tip" style="left: {Math.min(bx(hover) + bw + 10, W - 200)}px">
        <div class="tip-h">{label(b.at, true)} · {num(b.commits)} commits</div>
        <div class="row"><i style="background: var(--add)"></i>Added<b class="num"><Delta v={b.added} kind="add" /></b></div>
        <div class="row"><i style="background: var(--del)"></i>Removed<b class="num"><Delta v={b.removed} kind="del" /></b></div>
        <div class="row total"><i class="line"></i>{netLabel}<b class="num"><Delta v={b.net_code} kind="net" /></b></div>
        {#if highlight.has(+new Date(b.at))}<div class="simp">Simplification week</div>{/if}
        {#if b.commits}<div class="muted">Click for the commits</div>{/if}
      </div>
    {/if}
  {/if}
</div>

<style>
  .chart {
    position: relative;
    --add: var(--series-1);
    --del: #ec4647;
  }
  @media (prefers-color-scheme: dark) {
    .chart { --del: #eb6263; }
  }
  .legend { display: flex; gap: 16px; flex-wrap: wrap; font-size: 13px; margin-bottom: 6px; }
  .legend span { display: inline-flex; align-items: center; gap: 6px; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; }
  i.line { height: 2px; width: 14px; border-radius: 1px; background: var(--text-primary); }
  .grid { stroke: var(--grid); stroke-width: 1; }
  .zero { stroke: var(--text-secondary); stroke-width: 1; }
  .axis { fill: var(--text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
  .net { fill: none; stroke: var(--text-primary); stroke-width: 2; stroke-linejoin: round; }
  .net-dot { fill: var(--text-primary); stroke: var(--surface-1); stroke-width: 2; }
  .pick { cursor: pointer; }
  .pick:focus { outline: none; }
  .pick:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .empty { padding: 60px 0; text-align: center; }
  .tip {
    position: absolute; top: 40px; width: 186px; pointer-events: none;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 4px; }
  .row { display: flex; align-items: center; gap: 6px; padding: 1px 0; }
  .row b { margin-left: auto; font-weight: 600; }
  .total { border-top: 1px solid var(--border); margin-top: 3px; padding-top: 3px; }
  .simp { color: var(--series-3); font-weight: 600; margin-top: 3px; }
</style>
