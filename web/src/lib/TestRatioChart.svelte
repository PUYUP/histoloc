<script>
  import { day, num, short } from './fmt.js';
  import { dateTicks, niceScale } from './ticks.js';

  let { report = null } = $props();

  const M = { top: 10, right: 14, bottom: 28, left: 48 };
  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  let W = $state(800);
  let hover = $state(null);

  const pct = (v, d = 1) => (v === null || v === undefined ? '–' : `${(100 * v).toFixed(d)}%`);

  let buckets = $derived(report?.buckets ?? []);
  let ts = $derived(buckets.map((b) => +new Date(b.at)));
  let maxPct = $derived(Math.max(25, ...buckets.map((b) => (b.ratio ?? 0) * 100)));
  let scale = $derived(niceScale(maxPct));
  let yTicks = $derived(Array.from({ length: Math.round(scale.top / scale.step) + 1 }, (_, i) => i * scale.step));

  let iw = $derived(Math.max(100, W - M.left - M.right));
  let ih = 210 - M.top - M.bottom;
  const x = (t) => M.left + (ts.length > 1 ? ((t - ts[0]) / (ts.at(-1) - ts[0])) * iw : iw / 2);
  const y = (vPct) => M.top + ih - (vPct / scale.top) * ih;
  let xTicks = $derived(ts.length ? dateTicks(ts[0], ts.at(-1), iw) : []);

  let ratioPath = $derived.by(() => {
    let d = '';
    let open = false;
    for (let i = 0; i < buckets.length; i++) {
      const r = buckets[i].ratio;
      if (r === null || r === undefined) {
        open = false;
        continue;
      }
      d += `${open ? 'L' : 'M'}${x(ts[i]).toFixed(1)},${y(r * 100).toFixed(1)}`;
      open = true;
    }
    return d;
  });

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

  let tip = $derived(hover !== null && buckets[hover] ? buckets[hover] : null);
</script>

{#if !report}
  <p class="muted none">Loading…</p>
{:else if !report.buckets?.length}
  <p class="muted none">No analysed src or test additions yet.</p>
{:else}
  <div class="facts">
    <div>
      <div class="big">{pct(report.ratio)}</div>
      <div class="muted small">tests vs src added<br />({short(report.tests_added)} tests / {short(report.src_added)} src lines)</div>
    </div>
    <div>
      <div class="big">{pct(report.share)}</div>
      <div class="muted small">of new src + tests<br />lines were tests</div>
    </div>
  </div>

  <div class="chart" bind:clientWidth={W}>
    <div class="legend">
      <span><i style="background: var(--series-3)"></i>Tests added ÷ src added (per month)</span>
    </div>
    <svg width={W} height={210} role="img" aria-label="Monthly ratio of test lines added to src lines added">
      {#each yTicks as v}
        <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class={v === 0 ? 'zero' : 'grid'} />
        <text x={M.left - 8} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">{Math.round(v)}%</text>
      {/each}
      {#if scale.top >= 100}
        <line x1={M.left} x2={M.left + iw} y1={y(100)} y2={y(100)} class="ref" />
      {/if}
      {#each xTicks as tk}<text x={x(tk.t)} y={210 - 8} class="axis" text-anchor="middle">{tk.label}</text>{/each}

      <path d={ratioPath} class="line" style="stroke: var(--series-3)" />

      {#if buckets.length === 1 && buckets[0].ratio != null}
        <circle cx={x(ts[0])} cy={y(buckets[0].ratio * 100)} r="3.5" style="fill: var(--series-3)" />
      {/if}

      {#if tip}
        <line x1={x(ts[hover])} x2={x(ts[hover])} y1={M.top} y2={M.top + ih} class="cross" />
        {#if tip.ratio != null}
          <circle cx={x(ts[hover])} cy={y(tip.ratio * 100)} r="4" class="dot" style="fill: var(--series-3)" />
        {/if}
      {/if}

      <rect x={M.left} y={M.top} width={iw} height={ih} fill="transparent" role="presentation" onmousemove={onMove} onmouseleave={() => (hover = null)} />
    </svg>
    {#if tip}
      <div class="tip" style="left: {x(ts[hover]) > W / 2 ? x(ts[hover]) - 224 : x(ts[hover]) + 12}px">
        <div class="tip-h">{monthLabel(ts[hover])}</div>
        <div class="row">src added<b class="num">+{num(tip.src_added)}</b></div>
        <div class="row">tests added<b class="num">+{num(tip.tests_added)}</b></div>
        <div class="row"><i style="background: var(--series-3)"></i>Ratio (tests / src)<b class="num">{pct(tip.ratio)}</b></div>
      </div>
    {/if}
  </div>

  {#if report.ai}
    <div class="ai-cmp">
      <div class="title">Do commits crediting AI add tests at the same rate?</div>
      <table>
        <thead><tr><th>Group</th><th class="num">Commits</th><th class="num">src added</th><th class="num">tests added</th><th class="num">Tests / src</th><th class="num">Test share</th></tr></thead>
        <tbody>
          <tr>
            <td>Crediting AI</td>
            <td class="num">{num(report.ai.with.commits)}</td>
            <td class="num">+{num(report.ai.with.src_added)}</td>
            <td class="num">+{num(report.ai.with.tests_added)}</td>
            <td class="num"><b>{pct(report.ai.with.ratio)}</b></td>
            <td class="num">{pct(report.ai.with.share)}</td>
          </tr>
          <tr>
            <td>Other commits</td>
            <td class="num">{num(report.ai.others.commits)}</td>
            <td class="num">+{num(report.ai.others.src_added)}</td>
            <td class="num">+{num(report.ai.others.tests_added)}</td>
            <td class="num"><b>{pct(report.ai.others.ratio)}</b></td>
            <td class="num">{pct(report.ai.others.share)}</td>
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
  .ref { stroke: var(--border); stroke-width: 1; stroke-dasharray: 4 3; }
  .axis { fill: var(--text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
  .line { fill: none; stroke-width: 2; stroke-linejoin: round; stroke-linecap: round; }
  .cross { stroke: var(--text-primary); stroke-width: 1; }
  .dot { stroke: var(--surface-1); stroke-width: 1.5; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; flex: none; }
  .tip {
    position: absolute; top: 32px; width: 210px; pointer-events: none; z-index: 1;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 4px; }
  .row { display: flex; align-items: center; gap: 6px; padding: 1px 0; }
  .row b { margin-left: auto; font-weight: 600; }
  .ai-cmp { margin-top: 18px; max-width: 680px; }
  .title { font-size: 13px; font-weight: 600; margin-bottom: 6px; }
  .note { margin: 8px 0 0; }
</style>
