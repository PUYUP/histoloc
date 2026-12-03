<script>
  import BarChart from './BarChart.svelte';
  import { num, day } from './fmt.js';

  let { report, bucket = 'month', kindsText = '' } = $props();

  const TOOL = {
    claude: 'Claude', amp: 'Amp', cursor: 'Cursor', copilot: 'GitHub Copilot', codex: 'Codex', gemini: 'Gemini', devin: 'Devin', jules: 'Jules',
    openhands: 'OpenHands', aider: 'Aider', droid: 'Droid (Factory)', sweep: 'Sweep', 'google-agent': 'Google internal agent', other: 'Not named'
  };
  const pct = (a, b) => (b ? (100 * a) / b : 0);
  const show = (v) => `${v > 0 && v < 0.1 ? '<0.1' : v.toFixed(v && v < 10 ? 1 : 0)}%`;
  // before the first such commit there is nothing to see
  let since = $derived((report?.buckets ?? []).slice(Math.max(0, (report?.buckets ?? []).findIndex((b) => b.ai_commits > 0) - 1)));
  let commits = $derived(since.map((b) => ({ at: b.at, value: pct(b.ai_commits, b.commits), extra: `${num(b.ai_commits)} of ${num(b.commits)} commits` })));
  let lines = $derived(since.map((b) => ({ at: b.at, value: pct(b.ai_added, b.added), extra: `${num(b.ai_added)} of ${num(b.added)} lines` })));
</script>

{#if !report}
  <p class="muted">Loading…</p>
{:else if !report.ai_commits}
  <p class="muted none">No commit here credits an AI tool. That does not mean none was used: only commits that say so can be counted.</p>
{:else}
  <div class="facts">
    <div><div class="big">{show(pct(report.ai_commits, report.commits))}</div><div class="muted small">of all commits credit an AI tool<br />{num(report.ai_commits)} of {num(report.commits)}</div></div>
    <div><div class="big">{show(pct(report.recent.ai_commits, report.recent.commits))}</div><div class="muted small">in the latest 90 days of work<br />{num(report.recent.ai_commits)} of {num(report.recent.commits)}</div></div>
    <div><div class="big">{day(report.first)}</div><div class="muted small">first commit crediting one</div></div>
  </div>
  <div class="multiples">
    <BarChart buckets={commits} {bucket} percent title="Commits crediting AI" unit="of commits" />
    <BarChart buckets={lines} {bucket} percent title="Added lines in those commits" unit="of added lines" />
  </div>
  <div class="tables">
    <div class="wide"><table>
      <thead><tr><th>Tool</th><th class="num">Commits</th><th class="num">Lines added</th><th>Active</th></tr></thead>
      <tbody>
        {#each report.tools as t}
          <tr><td>{TOOL[t.tool] ?? t.tool}</td><td class="num">{num(t.commits)}</td><td class="num">{num(t.added)}</td><td class="nowrap">{day(t.first)} – {day(t.last)}</td></tr>
        {/each}
      </tbody>
    </table></div>
    <div class="wide"><table>
      <thead><tr><th>Component</th><th class="num">Lines added</th><th class="num">In commits crediting AI</th></tr></thead>
      <tbody>
        {#each report.components as c}
          <tr><td>{c.component}</td><td class="num">{num(c.added)}</td><td class="num">{show(pct(c.ai_added, c.added))}</td></tr>
        {/each}
      </tbody>
    </table></div>
  </div>
  <p class="muted small note">
    Counted is what commits say: an AI tool as author or co-author, or a line such as Assisted-by. Work done with AI without saying so cannot be seen,
    and a commit that credits a tool may be largely written by its human author. Lines count {kindsText}; components since {day(report.first)}. Merges and bots are left out.
  </p>
{/if}

<style>
  .facts { display: flex; flex-wrap: wrap; gap: 12px 48px; margin-bottom: 18px; }
  .big { font-size: 24px; font-weight: 650; }
  .small { font-size: 12px; }
  .none { margin: 0; }
  .note { margin: 14px 0 0; }
  .multiples { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 20px; }
  .tables { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 20px; margin-top: 18px; align-items: start; overflow-x: auto; }
  @media (max-width: 800px) { .multiples, .tables { grid-template-columns: minmax(0, 1fr); } }
</style>
