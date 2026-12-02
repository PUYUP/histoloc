<script>
  import { goto } from '$app/navigation';
  import { KINDS, docsAsLines, kindMetric, num, short, day, sumKinds } from './fmt.js';

  /** points: [{id, series, kind, ref, at, major, by_kind: {src: {code,...}}}] */
  let { points = [], metric = 'code', visible = new Set(KINDS) } = $props();

  const H = 340;
  const M = { top: 16, right: 20, bottom: 30, left: 56 };
  let W = $state(800);
  let hover = $state(null);

  const SLOT = { src: 1, tests: 2, vendor: 3, docs: 4, other: 5 };
  const LABEL = { src: 'Source', tests: 'Tests', vendor: 'Vendored', docs: 'Docs', other: 'Other' };

  // value of one kind (folding generated/examples/... into "other")
  const val = (p, k) => sumKinds(p.by_kind, kindMetric(k, metric), new Set([k]));
  const label = (k) => LABEL[k] + (docsAsLines(k, metric) ? ' (all lines)' : '');

  // A source with daily samples is drawn as one line (daily + HEAD). Without them,
  // release tags are drawn one line per major version: 12.x patches released after
  // 13.0 would otherwise zig-zag between the two branches. With a single release per major
  // (Chromium milestones) there are no such branches, and all releases form one line.
  let lines = $derived.by(() => {
    const daily = new Set(points.filter((p) => p.kind === 'daily').map((p) => p.series));
    const perMajor = new Map(); // "series:major" -> number of releases
    for (const p of points) {
      if (p.kind === 'tag' && p.at) perMajor.set(`${p.series}:${p.major}`, (perMajor.get(`${p.series}:${p.major}`) ?? 0) + 1);
    }
    const branched = new Set([...perMajor].filter(([, n]) => n > 1).map(([k]) => k.slice(0, k.lastIndexOf(':'))));
    const groups = new Map();
    for (const p of points) {
      if (!p.at) continue;
      let key;
      if (daily.has(p.series)) {
        if (p.kind === 'tag') continue;
        key = p.series;
      } else if (!branched.has(p.series)) {
        key = p.series;
      } else {
        key = p.kind === 'head' ? `${p.series}:head` : `${p.series}:${p.major}`;
      }
      if (!groups.has(key)) groups.set(key, []);
      groups.get(key).push({ ...p, t: +new Date(p.at) });
    }
    // HEAD continues the newest major's line
    for (const [key, ps] of groups) {
      if (!key.endsWith(':head')) continue;
      const series = key.slice(0, -5);
      const majors = [...groups.keys()].filter((k) => k.startsWith(series + ':') && k !== key);
      const newest = majors.sort((a, b) => +b.split(':').pop() - +a.split(':').pop())[0];
      if (newest) {
        groups.get(newest).push(...ps);
        groups.delete(key);
      }
    }
    return [...groups].map(([key, line]) => ({ key, line: line.sort((a, b) => a.t - b.t) }));
  });

  let shown = $derived(KINDS.filter((k) => visible.has(k)));
  // docs in another unit (all lines) must not be added to lines of code
  let summed = $derived(shown.filter((k) => !docsAsLines(k, metric)));
  let all = $derived(lines.flatMap((l) => l.line));
  let t0 = $derived(Math.min(...all.map((p) => p.t)));
  let t1 = $derived(Math.max(...all.map((p) => p.t)));
  let yMax = $derived(Math.max(1, ...all.flatMap((p) => shown.map((k) => val(p, k)))));

  function nice(max) {
    const step = 10 ** Math.floor(Math.log10(max / 4));
    const m = [1, 2, 2.5, 5, 10].find((f) => max / (step * f) <= 5) * step;
    return { top: Math.ceil(max / m) * m, step: m };
  }
  let yScale = $derived(nice(yMax));
  let iw = $derived(Math.max(100, W - M.left - M.right));
  let ih = H - M.top - M.bottom;
  const x = (t) => M.left + (t1 === t0 ? iw / 2 : ((t - t0) / (t1 - t0)) * iw);
  const y = (v) => M.top + ih - (v / yScale.top) * ih;

  let yTicks = $derived(Array.from({ length: Math.round(yScale.top / yScale.step) + 1 }, (_, i) => i * yScale.step));
  // pick the finest calendar unit that still leaves ~80px per label
  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  let xTicks = $derived.by(() => {
    if (!isFinite(t0) || t1 <= t0) return [];
    const room = Math.max(2, Math.floor(iw / 80));
    const DAY = 86400000;
    const units = [
      { months: 0, days: 7, label: (d) => `${d.getUTCDate()} ${MON[d.getUTCMonth()]}` },
      { months: 1, label: (d) => (d.getUTCMonth() === 0 ? `${MON[0]} ${d.getUTCFullYear()}` : MON[d.getUTCMonth()]) },
      { months: 3, label: (d) => `${MON[d.getUTCMonth()]} ${d.getUTCFullYear()}` },
      { months: 12, label: (d) => `${d.getUTCFullYear()}` }
    ];
    for (const u of [...units, { months: 24, label: units[3].label }, { months: 60, label: units[3].label }]) {
      const ticks = [];
      const a = new Date(t0);
      if (u.months === 0) {
        // weeks: start at the next Monday
        let t = Date.UTC(a.getUTCFullYear(), a.getUTCMonth(), a.getUTCDate());
        t += ((8 - new Date(t).getUTCDay()) % 7 || 7) * DAY;
        for (; t <= t1; t += 7 * DAY) ticks.push(t);
      } else {
        let y = a.getUTCFullYear(), m = Math.ceil((a.getUTCMonth() + 1) / u.months) * u.months;
        if (u.months >= 12) { y = Math.ceil((y + 1) / (u.months / 12)) * (u.months / 12); m = 0; }
        for (let t = Date.UTC(y, m, 1); t <= t1; t = Date.UTC(new Date(t).getUTCFullYear(), new Date(t).getUTCMonth() + u.months, 1))
          if (t >= t0) ticks.push(t);
      }
      if (ticks.length <= room) return ticks.map((t) => ({ t, label: u.label(new Date(t)) }));
    }
    return [];
  });

  function path(line, k) {
    return line.map((p, i) => `${i ? 'L' : 'M'}${x(p.t).toFixed(1)},${y(val(p, k)).toFixed(1)}`).join('');
  }

  // first release of each major version (v5.0.0, 120.0.6099.0 ...) as labelled markers
  let majors = $derived.by(() => {
    const seen = new Map();
    for (const p of points) {
      if (p.kind !== 'tag' || p.prerelease || p.major == null || !p.at) continue;
      const key = `${p.series}:${p.major}`;
      const t = +new Date(p.at);
      if (!seen.has(key) || seen.get(key).t > t) seen.set(key, { ...p, t });
    }
    const ms = [...seen.values()].sort((a, b) => a.t - b.t);
    // thin labels so they never collide
    let lastEnd = -Infinity;
    return ms.map((m) => {
      const label = m.ref.replace(/\.0(\.\d+)*\.0$|\.0\.0$/, '');
      const show = x(m.t) > lastEnd + 6;
      if (show) lastEnd = x(m.t) + 3 + label.length * 6.2; // ~6.2px per char at 10px
      return { ...m, label, show };
    });
  });

  function onMove(e) {
    // x() is in SVG coordinates, so measure the mouse against the SVG, not the hit rect
    const r = e.currentTarget.ownerSVGElement.getBoundingClientRect();
    const mx = e.clientX - r.left, my = e.clientY - r.top;
    // nearest point in 2D across the visible lines: with several series on the same
    // dates, the vertical position decides which one the reader is pointing at
    let best = null, bd = Infinity;
    for (const p of all) {
      const dx = x(p.t) - mx;
      for (const k of shown) {
        const dy = y(val(p, k)) - my;
        const d = dx * dx + dy * dy;
        if (d < bd) { bd = d; best = p; }
      }
    }
    hover = best;
  }
</script>

<div class="chart" bind:clientWidth={W}>
  <div class="legend" aria-label="legend">
    {#each shown as k}
      <span><i style="background: var(--series-{SLOT[k]})"></i>{label(k)}</span>
    {/each}
  </div>

  {#if all.length === 0}
    <p class="muted empty">No scanned snapshots yet.</p>
  {:else}
    <svg width={W} height={H} role="img" aria-label="Lines of {metric} over time by kind">
      {#each yTicks as v}
        <line x1={M.left} x2={M.left + iw} y1={y(v)} y2={y(v)} class="grid" />
        <text x={M.left - 8} y={y(v)} class="axis" text-anchor="end" dominant-baseline="middle">{short(v)}</text>
      {/each}
      {#each xTicks as tk}
        <text x={x(tk.t)} y={H - 8} class="axis" text-anchor="middle">{tk.label}</text>
      {/each}

      {#each majors as m}
        {#if m.show}
          <line x1={x(m.t)} x2={x(m.t)} y1={M.top} y2={M.top + ih} class="major" />
          <text x={x(m.t) + 3} y={M.top + 10} class="axis small">{m.label}</text>
        {/if}
      {/each}

      {#each lines as l}
        {#each shown as k}
          {#if l.line.length === 1}
            <circle cx={x(l.line[0].t)} cy={y(val(l.line[0], k))} r="2.5" style="fill: var(--series-{SLOT[k]})" />
          {:else}
            <path d={path(l.line, k)} class="line" style="stroke: var(--series-{SLOT[k]})" />
          {/if}
        {/each}
      {/each}

      {#if hover}
        <line x1={x(hover.t)} x2={x(hover.t)} y1={M.top} y2={M.top + ih} class="cross" />
        {#each shown as k}
          <circle cx={x(hover.t)} cy={y(val(hover, k))} r="4.5" class="dot" style="fill: var(--series-{SLOT[k]})" />
        {/each}
      {/if}

      <!-- hit area larger than the marks -->
      <rect
        x={M.left} y={M.top} width={iw + M.right} height={ih} fill="transparent"
        role="presentation"
        onmousemove={onMove}
        onmouseleave={() => (hover = null)}
        onclick={() => hover && goto(`/s/${hover.id}`)}
        style="cursor: {hover ? 'pointer' : 'default'}"
      />
    </svg>

    {#if hover}
      <div class="tip" style="left: {Math.min(x(hover.t) + 12, W - 210)}px">
        <div class="tip-h">{day(hover.at)} · {hover.series}{hover.kind === 'daily' ? '' : ` · ${hover.ref}`}</div>
        {#each shown as k}
          <div class="row"><i style="background: var(--series-{SLOT[k]})"></i>{label(k)}<b class="num">{num(val(hover, k))}</b></div>
        {/each}
        {#if summed.length}
          <div class="row total">{summed.length < shown.length ? 'Total without docs' : 'Total'}<b class="num">{num(summed.reduce((s, k) => s + val(hover, k), 0))}</b></div>
        {/if}
        <div class="muted hint">click for details</div>
      </div>
    {/if}
  {/if}
</div>

<style>
  .chart { position: relative; }
  .legend { display: flex; gap: 16px; flex-wrap: wrap; font-size: 13px; margin-bottom: 6px; }
  .legend span { display: inline-flex; align-items: center; gap: 6px; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; }
  .grid { stroke: var(--grid); stroke-width: 1; }
  .major { stroke: var(--border); stroke-dasharray: 2 3; }
  .axis { fill: var(--text-secondary); font-size: 11px; font-variant-numeric: tabular-nums; }
  .small { font-size: 10px; }
  .line { fill: none; stroke-width: 2; stroke-linejoin: round; stroke-linecap: round; }
  .cross { stroke: var(--text-secondary); stroke-width: 1; }
  .dot { stroke: var(--surface-1); stroke-width: 2; }
  .empty { padding: 60px 0; text-align: center; }
  .tip {
    position: absolute; top: 40px; width: 196px; pointer-events: none;
    background: var(--surface-1); border: 1px solid var(--border); border-radius: 8px;
    padding: 8px 10px; font-size: 12px; box-shadow: 0 4px 14px rgb(0 0 0 / .12);
  }
  .tip-h { font-weight: 600; margin-bottom: 4px; }
  .row { display: flex; align-items: center; gap: 6px; padding: 1px 0; }
  .row b { margin-left: auto; font-weight: 600; }
  .total { border-top: 1px solid var(--border); margin-top: 3px; padding-top: 3px; }
  .hint { margin-top: 4px; font-size: 11px; }
</style>
