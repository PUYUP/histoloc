<script>
  import { num, short } from './fmt.js';

  /**
   * One measure per period. buckets: [{at, value, extra?}]; `extra` is an optional
   * second line for the tooltip (e.g. "3 new contributors"). onpick(bucket, label) makes the bars
   * clickable; with the keyboard: arrows to choose, Enter to open.
   */
  let { buckets = [], bucket = 'month', title = '', unit = '', percent = false, onpick = null } = $props();

  const H = 180;
  const M = { top: 10, right: 10, bottom: 26, left: 44 };
  let W = $state(400);
  let hover = $state(null);

  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  function label(t, long = false) {
    const d = new Date(t);
    const y = d.getUTCFullYear(), m = d.getUTCMonth();
    if (bucket === 'week') return `${d.getUTCDate()} ${MON[m]}${long ? ' ' + y : ''}`;
    if (bucket === 'month') return long || m === 0 ? `${MON[m]} ${y}` : MON[m];
    if (bucket === 'quarter') return `Q${Math.floor(m / 3) + 1} ${y}`;
    return `${y}`;
  }

  let iw = $derived(Math.max(60, W - M.left - M.right));
  let ih = H - M.top - M.bottom;
  let n = $derived(buckets.length);
  let band = $derived(n ? iw / n : iw);
  let gap = $derived(band > 6 ? 2 : 0);
  let bw = $derived(Math.max(1, band - gap));
  let scale = $derived.by(() => {
    if (percent) return { top: 100, step: 25 };
    const max = Math.max(1, ...buckets.map((b) => b.value));
    const step = 10 ** Math.floor(Math.log10(max / 3));
    const s = [1, 2, 2.5, 5, 10].find((f) => max / (step * f) <= 4) * step;
    return { top: Math.ceil(max / s) * s, step: Math.max(1, s) };
  });
  let ticks = $derived(Array.from({ length: Math.round(scale.top / scale.step) + 1 }, (_, i) => i * scale.step));
  const y = (v) => M.top + ih - (v / scale.top) * ih;
  const bx = (i) => M.left + i * band + gap / 2;
  let every = $derived(Math.max(1, Math.ceil(64 / band)));

  function bar(x, w, v) {
    const y1 = y(v), y0 = y(0), h = y0 - y1;
    if (h < 0.5) return '';
    const r = Math.min(4, w / 2, h);
    return `M${x},${y0} L${x},${y1 + r} Q${x},${y1} ${x + r},${y1} L${x + w - r},${y1} Q${x + w},${y1} ${x + w},${y1 + r} L${x + w},${y0} Z`;
  }

  function onMove(e) {
    const r = e.currentTarget.ownerSVGElement.getBoundingClientRect();
    const i = Math.floor((e.clientX - r.left - M.left) / band);
    hover = i >= 0 && i < n ? i : null;
  }
  const pick = () => {
    const b = buckets[hover];
    if (onpick && b?.value) onpick(b, (bucket === 'week' ? 'week of ' : '') + label(b.at, true));
  };
  function onKey(e) {
    const to = { ArrowLeft: (hover ?? n) - 1, ArrowRight: (hover ?? -1) + 1, Home: 0, End: n - 1 }[e.key];
    if (to !== undefined) hover = Math.max(0, Math.min(n - 1, to));
    else if (e.key === 'Enter' || e.key === ' ') pick();
    else return;
    e.preventDefault();
  }
</script>

<div class="chart" bind:clientWidth={W}>
  <div class="title">{title}</div>
  {#if n === 0}
    <p class="muted empty">No data yet.</p>
  {:else}
    <svg width={W} height={H} role="img" aria-label={title}>
      {#each ticks as v}
        <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class={v === 0 ? 'zero' : 'grid'} />
        <text x={M.left - 6} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">{percent ? `${v}%` : short(v)}</text>
      {/each}
      {#each buckets as b, i}
        <path d={bar(bx(i), bw, b.value)} class="bar" opacity={hover === null || hover === i ? 1 : 0.45} />
        {#if i % every === 0}
          <text x={bx(i) + bw / 2} y={H - 8} class="axis" text-anchor="middle">{label(b.at)}</text>
        {/if}
      {/each}
      {#if onpick}
        <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" class="pick" role="slider" tabindex="0"
          aria-label="{title}: arrow keys choose a period, Enter lists what is in it"
          aria-valuemin="0" aria-valuemax={n - 1} aria-valuenow={hover ?? n - 1}
          aria-valuetext={buckets[hover ?? n - 1] && `${label(buckets[hover ?? n - 1].at, true)}: ${num(buckets[hover ?? n - 1].value)} ${unit}`}
          onmousemove={onMove} onmouseleave={() => (hover = null)} onblur={() => (hover = null)}
          onclick={(e) => { onMove(e); pick(); }} onkeydown={onKey} />
      {:else}
        <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" role="presentation"
          onmousemove={onMove} onmouseleave={() => (hover = null)} />
      {/if}
    </svg>
    {#if hover !== null}
      {@const b = buckets[hover]}
      <div class="tip" style="left: {Math.min(bx(hover) + bw + 8, W - 170)}px">
        <div class="tip-h">{label(b.at, true)}</div>
        <div><b class="num">{percent ? `${b.value.toFixed(b.value && b.value < 10 ? 1 : 0)}%` : num(b.value)}</b> {unit}</div>
        {#if b.extra}<div class="muted">{b.extra}</div>{/if}
        {#if onpick && b.value}<div class="muted">Click for the list</div>{/if}
      </div>
    {/if}
  {/if}
</div>

<style>
  .chart { position: relative; }
  .title { font-size: 13px; font-weight: 600; margin-bottom: 4px; }
  .grid { stroke: var(--grid); stroke-width: 1; }
  .zero { stroke: var(--text-secondary); stroke-width: 1; }
  .axis { fill: var(--text-secondary); font-size: 10.5px; font-variant-numeric: tabular-nums; }
  .bar { fill: var(--series-1); }
  .pick { cursor: pointer; }
  .pick:focus { outline: none; }
  .pick:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
  .empty { padding: 40px 0; text-align: center; }
  .tip {
    position: absolute; top: 28px; width: 160px; pointer-events: none;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 6px 9px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 2px; }
</style>
