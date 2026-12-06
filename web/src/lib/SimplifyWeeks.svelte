<script>
  import Delta from './Delta.svelte';
  import { day, num } from './fmt.js';

  let { report = null, onpick = null } = $props();

  const pct = (v, d = 1) => (v === null || v === undefined ? '–' : `${(100 * v).toFixed(d)}%`);
  let share = $derived(report?.weeks ? report.count / report.weeks : 0);
</script>

{#if !report}
  <p class="muted none">Loading…</p>
{:else if !report.count}
  <p class="muted none">No weeks found where src code shrank by at least 20 lines while tests stayed flat or grew.</p>
{:else}
  <div class="facts">
    <div>
      <div class="big">{num(report.count)} weeks</div>
      <div class="muted small">{pct(share)} of {num(report.weeks)} active weeks<br />trimmed src while keeping/growing tests</div>
    </div>
    <div>
      <div class="big">−{num(report.src_reduced)} lines</div>
      <div class="muted small">net src code removed<br />in those weeks</div>
    </div>
    <div>
      <div class="big"><Delta v={report.tests_net} kind="net" /> lines</div>
      <div class="muted small">net test code change<br />in the same weeks</div>
    </div>
  </div>

  <div class="scroll">
    <table>
      <thead><tr><th>Week of</th><th class="num">Commits</th><th class="num">src net</th><th class="num">tests net</th></tr></thead>
      <tbody>
        {#each report.recent as w}
          <tr>
            <td>
              {#if onpick}
                <button class="link" onclick={() => onpick(w.at)}>{day(w.at)}</button>
              {:else}
                {day(w.at)}
              {/if}
            </td>
            <td class="num">{num(w.commits)}</td>
            <td class="num"><Delta v={w.src_net} kind="net" /></td>
            <td class="num"><Delta v={w.tests_net} kind="net" /></td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<style>
  .facts { display: flex; flex-wrap: wrap; gap: 12px 44px; margin-bottom: 14px; }
  .big { font-size: 24px; font-weight: 650; }
  .small { font-size: 12px; }
  .none { margin: 0; }
  .scroll { overflow: auto; max-height: 300px; }
  .link { background: none; border: 0; padding: 0; color: var(--accent); cursor: pointer; font: inherit; }
  .link:hover { text-decoration: underline; }
</style>
