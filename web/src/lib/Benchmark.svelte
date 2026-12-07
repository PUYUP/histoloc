<script>
  import { num, short } from './fmt.js';

  let { report = null } = $props();

  const pct = (v, d = 0) => `${(100 * v).toFixed(d)}%`;
  let rows = $derived.by(() => {
    if (!report) return [];
    const out = [];
    if (report.code) {
      out.push({
        label: 'Codebase size',
        val: short(report.code.value) + ' lines',
        med: short(report.code.median),
        range: `${short(report.code.p25)}–${short(report.code.p75)}`,
        pct: report.code.percentile,
        peers: report.code.peers
      });
    }
    if (report.test_share) {
      out.push({
        label: 'Test share (latest)',
        val: pct(report.test_share.value, 1),
        med: pct(report.test_share.median, 1),
        range: `${pct(report.test_share.p25)}–${pct(report.test_share.p75)}`,
        pct: report.test_share.percentile,
        peers: report.test_share.peers
      });
    }
    if (report.commit_median) {
      out.push({
        label: 'Median change size (30d)',
        val: `${num(Math.round(report.commit_median.value))} lines`,
        med: `${num(Math.round(report.commit_median.median))}`,
        range: `${num(Math.round(report.commit_median.p25))}–${num(Math.round(report.commit_median.p75))}`,
        pct: report.commit_median.percentile,
        peers: report.commit_median.peers
      });
    }
    if (report.test_new_ratio) {
      out.push({
        label: 'Tests vs src added (30d)',
        val: pct(report.test_new_ratio.value, 1),
        med: pct(report.test_new_ratio.median, 1),
        range: `${pct(report.test_new_ratio.p25)}–${pct(report.test_new_ratio.p75)}`,
        pct: report.test_new_ratio.percentile,
        peers: report.test_new_ratio.peers
      });
    }
    return out;
  });
</script>

{#if !report}
  <p class="muted none">Loading…</p>
{:else if !rows.length}
  <p class="muted none">Not enough public projects yet to benchmark against.</p>
{:else}
  <p class="muted small sub">Compared against {num(report.total_projects)} public projects tracked in histoloc.</p>
  <div class="scroll">
    <table>
      <thead>
        <tr>
          <th>Metric</th>
          <th class="num">This project</th>
          <th class="num">Public median</th>
          <th class="num">Middle 50%</th>
          <th>Percentile</th>
        </tr>
      </thead>
      <tbody>
        {#each rows as r}
          <tr>
            <td>{r.label}</td>
            <td class="num"><b>{r.val}</b></td>
            <td class="num">{r.med}</td>
            <td class="num muted">{r.range}</td>
            <td>
              <div class="pbar" title="Higher than {r.pct}% of {r.peers} projects">
                <div class="track"><div class="fill" style="width: {r.pct}%"></div></div>
                <span class="num small">{r.pct}th</span>
              </div>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<style>
  .none { margin: 0; }
  .small { font-size: 12px; }
  .sub { margin: 0 0 10px; }
  .scroll { overflow-x: auto; }
  .pbar { display: flex; align-items: center; gap: 8px; min-width: 120px; }
  .track { flex: 1; height: 8px; border-radius: 4px; background: var(--grid); overflow: hidden; }
  .fill { height: 100%; background: var(--series-1); border-radius: 4px; }
</style>
