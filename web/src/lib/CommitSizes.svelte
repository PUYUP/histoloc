<script>
  import { day, num, short } from './fmt.js';
  import { dateTicks, niceScale } from './ticks.js';

  let { report = null, bucket = 'month', kindsText = '' } = $props();

  const M = { top: 10, right: 14, bottom: 28, left: 52 };
  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  let W = $state(800);
  let hover = $state(null);

  const pct = (v, d = 1) => (v === null || v === undefined ? '–' : `${(100 * v).toFixed(d)}%`);

  let buckets = $derived(report?.buckets ?? []);
  let ts = $derived(buckets.map((b) => +new Date(b.at)));
  let scale = $derived(niceScale(Math.max(10, ...buckets.map((b) => b.p90))));
  let yTicks = $derived(Array.from({ length: Math.round(scale.top / scale.step) + 1 }, (_, i) => i * scale.step));

  let iw = $derived(Math.max(100, W - M.left - M.right));
  let ih = 210 - M.top - M.bottom;
  const x = (t) => M.left + (ts.length > 1 ? ((t - ts[0]) / (ts.at(-1) - ts[0])) * iw : iw / 2);
  const y = (v) => M.top + ih - (v / scale.top) * ih;
  let xTicks = $derived(ts.length ? dateTicks(ts[0], ts.at(-1), iw) : []);

  const linePath = (key) =>
    buckets.map((b, i) => `${i ? 'L' : 'M'}${x(ts[i]).toFixed(1)},${y(b[key]).toFixed(1)}`).join('');

  function periodLabel(t) {
    const d = new Date(t);
    const yr = d.getUTCFullYear(), m = d.getUTCMonth();
    if (bucket === 'week') return `week of ${d.getUTCDate()} ${MON[m]} ${yr}`;
    if (bucket === 'quarter') return `Q${Math.floor(m / 3) + 1} ${yr}`;
    if (bucket === 'year') return `${yr}`;
    return `${MON[m]} ${yr}`;
  }

  function onMove(e) {
    if (!ts.length) return;
    const r = e.currentTarget.ownerSVGElement.getBoundingClientRect();
    const t = ts[0] + ((e.clientX - r.left - M.left) / iw) * (ts.at(-1) - ts[0]);
    let best = 0;
    ts.forEach((v, i) => { if (Math.abs(v - t) < Math.abs(ts[best] - t)) best = i; });
    hover = best;
  }

  let tip = $derived(hover !== null && buckets[hover] ? buckets[hover] : null);
</script>

{#if !report}
  <p class="muted none">Loading…</p>
{:else if !report.commits}
  <p class="muted none">No analysed changes for {kindsText} yet.</p>
{:else}
  <div class="facts">
    <div>
      <div class="big">{num(Math.round(report.median))} lines</div>
      <div class="muted small">median change size<br />({num(report.commits)} changes, {kindsText})</div>
    </div>
    <div>
      <div class="big">{num(Math.round(report.p90))} lines</div>
      <div class="muted small">90th percentile<br />(90% of changes are at most this)</div>
    </div>
    <div>
      <div class="big">{pct(report.giant_share)}</div>
      <div class="muted small">over 1,000 lines<br />({num(report.giant_count)} of {num(report.commits)})</div>
    </div>
  </div>

  {#if buckets.length}
    <div class="chart" bind:clientWidth={W}>
      <div class="legend">
        <span><i style="background: var(--series-1)"></i>Median (lines)</span>
        <span><i style="background: var(--series-2)"></i>90th percentile (lines)</span>
      </div>
      <svg width={W} height={210} role="img" aria-label="Median and 90th percentile change size per {bucket}">
        {#each yTicks as v}
          <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class={v === 0 ? 'zero' : 'grid'} />
          <text x={M.left - 8} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">{short(v)}</text>
        {/each}
        {#each xTicks as tk}<text x={x(tk.t)} y={210 - 8} class="axis" text-anchor="middle">{tk.label}</text>{/each}

        <path d={linePath('p90')} class="line" style="stroke: var(--series-2)" />
        <path d={linePath('median')} class="line" style="stroke: var(--series-1)" />

        {#if buckets.length === 1}
          <circle cx={x(ts[0])} cy={y(buckets[0].p90)} r="3.5" style="fill: var(--series-2)" />
          <circle cx={x(ts[0])} cy={y(buckets[0].median)} r="3.5" style="fill: var(--series-1)" />
        {/if}

        {#if tip}
          <line x1={x(ts[hover])} x2={x(ts[hover])} y1={M.top} y2={M.top + ih} class="cross" />
          <circle cx={x(ts[hover])} cy={y(tip.p90)} r="4" class="dot" style="fill: var(--series-2)" />
          <circle cx={x(ts[hover])} cy={y(tip.median)} r="4" class="dot" style="fill: var(--series-1)" />
        {/if}

        <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" role="presentation" onmousemove={onMove} onmouseleave={() => (hover = null)} />
      </svg>
      {#if tip}
        <div class="tip" style="left: {x(ts[hover]) > W / 2 ? x(ts[hover]) - 234 : x(ts[hover]) + 12}px">
          <div class="tip-h">{periodLabel(ts[hover])}</div>
          <div class="row">Changes<b class="num">{num(tip.commits)}</b></div>
          <div class="row"><i style="background: var(--series-1)"></i>Median<b class="num">{num(Math.round(tip.median))}</b></div>
          <div class="row"><i style="background: var(--series-2)"></i>90th pct<b class="num">{num(Math.round(tip.p90))}</b></div>
          <div class="row">&gt; 1,000 lines<b class="num">{num(tip.giant_count)} ({pct(tip.giant_share)})</b></div>
        </div>
      {/if}
    </div>
  {/if}

  {#if report.ai}
    <div class="ai-cmp">
      <div class="title">How big are commits crediting AI?</div>
      <table>
        <thead><tr><th>Group</th><th class="num">Commits</th><th class="num">Median</th><th class="num">90th pct</th><th class="num">&gt; 1,000 lines</th></tr></thead>
        <tbody>
          <tr>
            <td>Crediting AI</td>
            <td class="num">{num(report.ai.with.commits)}</td>
            <td class="num">{num(Math.round(report.ai.with.median))}</td>
            <td class="num">{num(Math.round(report.ai.with.p90))}</td>
            <td class="num">{pct(report.ai.with.giant_share)} <span class="muted">({num(report.ai.with.giant_count)})</span></td>
          </tr>
          <tr>
            <td>Other commits</td>
            <td class="num">{num(report.ai.others.commits)}</td>
            <td class="num">{num(Math.round(report.ai.others.median))}</td>
            <td class="num">{num(Math.round(report.ai.others.p90))}</td>
            <td class="num">{pct(report.ai.others.giant_share)} <span class="muted">({num(report.ai.others.giant_count)})</span></td>
          </tr>
        </tbody>
      </table>
      <p class="muted small note">Commits since {day(report.ai.since)}, merges and bots left out.</p>
    </div>
  {/if}
{/if}

<style>
  .facts { display: flex; flex-wrap: wrap; gap: 12px 44px; margin-bottom: 14px; }
  .big { font-size: 24px; font-weight: 650; }
  .small { font-size: 12px; }
  .none { margin: 0; }
  .chart { position: relative; }
  .legend { display: flex; gap: 16px; font-size: 12px; color: var(--text-secondary); margin: 2px 0 6px; }
  .legend span { display: inline-flex; align-items: center; gap: 6px; }
  .grid { stroke: var(--grid); stroke-width: 1; }
  .zero { stroke: var(--border); stroke-width: 1; }
  .axis { fill: var(--text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
  .line { fill: none; stroke-width: 2; stroke-linejoin: round; stroke-linecap: round; }
  .cross { stroke: var(--text-primary); stroke-width: 1; }
  .dot { stroke: var(--surface-1); stroke-width: 1.5; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; flex: none; }
  .tip {
    position: absolute; top: 32px; width: 220px; pointer-events: none; z-index: 1;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 4px; }
  .row { display: flex; align-items: center; gap: 6px; padding: 1px 0; }
  .row b { margin-left: auto; font-weight: 600; }
  .ai-cmp { margin-top: 18px; max-width: 640px; }
  .title { font-size: 13px; font-weight: 600; margin-bottom: 6px; }
  .note { margin: 8px 0 0; }
</style>
