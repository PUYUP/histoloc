<script>
  import { num, short, day } from './fmt.js';
  import StackedArea from './StackedArea.svelte';
  import ShortLifeChart from './ShortLifeChart.svelte';

  let { report, multi = false } = $props();

  const pct = (v, d = 0) => (v === null || v === undefined ? '–' : `${(100 * v).toFixed(d)}%`);
  const AGE = { 7: '1 week', 30: '30 days', 90: '90 days', 180: '6 months', 365: '1 year', 730: '2 years', 1825: '5 years', 3650: '10 years' };

  // ages anything can be said about; the table keeps at most five
  let known = $derived((report?.ages ?? []).map((a, i) => ({ a, i })).filter(({ i }) => report.alive[i] !== null));
  let cols = $derived(known.length > 5 ? known.filter(({ a }) => a >= 30).slice(-5) : known);
  let long = $derived(known.filter(({ a }) => a <= 365).at(-1));

  let own = $derived([...new Set((report?.own ?? []).map((d) => d.split('/').slice(0, 2).join('/')))]);
  let most = $derived((report?.cohorts ?? []).reduce((m, c) => (!m || c.today > m.today ? c : m), null));

  // ---- layers: an ordered scale, one hue from light (old) to dark (new)
  let n = $derived(report?.cohorts.length ?? 0);
  const LOW = [132, 185, 249], HIGH = [15, 74, 150]; // both readable on light and dark ground
  const tint = (i) => `rgb(${LOW.map((l, c) => Math.round(l + (HIGH[c] - l) * (n > 1 ? i / (n - 1) : 1))).join(' ')})`;
  let series = $derived((report?.cohorts ?? []).map((c, i) => ({ label: c.label, color: tint(i), values: report.layers.map((l) => l.lines[i]) })));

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
  <p class="muted none">
    {#if report.missing?.too_large}
      Not available for this project: it has {num(report.missing.total)} commits, too many to follow every line through all of them.
    {:else if report.missing?.done}
      Being computed: {num(report.missing.done)} of {num(report.missing.total)} commits read so far ({pct(report.missing.done / report.missing.total)}). It appears here when all of them are.
    {:else}
      Not computed yet. It follows once the commits have been analysed.
    {/if}
  </p>
{:else}
  <div class="facts">
    {#if long}<div><div class="big">{pct(report.alive[long.i])}</div><div class="muted small">of lines are still there<br />after {AGE[long.a]}</div></div>{/if}
    <div><div class="big">{pct(report.today / report.written)}</div><div class="muted small">of all lines ever written are in the<br />code today: {short(report.today)} of {short(report.written)}</div></div>
    {#if most && n > 1}<div><div class="big">{most.label}</div><div class="muted small">gave the most of today's code:<br />{pct(most.today / report.today)} of it</div></div>{/if}
  </div>

  <div class="title">When today's code was written</div>
  <StackedArea times={report.layers.map((l) => l.at)} {series} rest="older" label="Lines of code over time by when they were written; the table below has the numbers" />

  <div class="scroll">
    <div class="wide"><table>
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
    </table></div>
  </div>

  {#if report.monthly_churn?.length}
    <div class="title churn">New code changed or removed soon after, by month</div>
    <ShortLifeChart months={report.monthly_churn} />
  {/if}

  {#if cmp}
    <div class="title ai">Do lines of commits crediting AI last as long?</div>
    <p class="verdict">{cmp.verdict}</p>
    <div class="wide"><table class="cmp">
      <thead><tr><th>Still there after</th><th>Commits crediting AI <span class="muted">({num(cmp.with.commits)})</span></th><th>Other commits <span class="muted">({num(cmp.others.commits)})</span></th></tr></thead>
      <tbody>
        {#each cmp.rows as r}
          <tr><td class="nowrap">{AGE[r.a]}</td><td>{@render range(cmp.with, r.i, 'var(--series-1)')}</td><td>{@render range(cmp.others, r.i, 'var(--series-2)')}</td></tr>
        {/each}
      </tbody>
    </table></div>
    {#if cmp.with.weeks2 != null || cmp.with.weeks4 != null}
      <p class="muted small note">
        Replaced within 2 weeks: <b>{pct(cmp.with.weeks2, 1)}</b> (AI) vs <b>{pct(cmp.others.weeks2, 1)}</b> (other)
        · within 4 weeks: <b>{pct(cmp.with.weeks4, 1)}</b> (AI) vs <b>{pct(cmp.others.weeks4, 1)}</b> (other).
      </p>
    {/if}
    <p class="muted small note">
      Commits since {day(cmp.since)}, the first one crediting a tool; merges and bots left out. The bars are 95% ranges. This compares what commits say, not who typed:
      other commits may have used AI too, and the two groups may do different kinds of work.
    </p>
  {/if}

  <p class="muted small note">
    Source and test lines{#if own.length}{' '}(here with {own.join(' and ')}, which the other statistics count as vendor){/if}, with comments and blank lines, followed through every commit{#if multi}{' '}of {report.series.join(' and ')}{/if} up to {day(report.until)}. Renamed files keep their lines. A line that is changed, even slightly,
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
  .churn { margin-top: 22px; }
  .ai { margin-top: 26px; font-size: 15px; }
  .verdict { margin: 2px 0 10px; }
  i { width: 10px; height: 10px; border-radius: 2px; display: inline-block; flex: none; }
  .scroll { overflow: auto; max-height: 420px; }
  .cmp { max-width: 820px; }
  .range { display: flex; align-items: center; gap: 12px; white-space: nowrap; }
  .track { position: relative; flex: 1; min-width: 90px; height: 10px; border-radius: 5px; background: var(--grid); }
  .ci { position: absolute; top: 0; height: 100%; border-radius: 5px; opacity: .4; }
  .pt { position: absolute; top: -1px; width: 4px; height: 12px; margin-left: -2px; border-radius: 2px; }
</style>
