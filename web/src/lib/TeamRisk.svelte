<script>
  import { num, day } from './fmt.js';

  let { report, multi = false } = $props();

  const DAY = 86400000;
  const AWAY = 180; // days without a commit anywhere in the project
  let all = $state(false);

  // "today" is the newest work in the project, so a finished project does not look abandoned by everyone
  let now = $derived(Math.max(0, ...(report?.components ?? []).map((c) => +new Date(c.last))));
  let rows = $derived(
    (report?.components ?? []).map((c) => {
      const top = c.top[0];
      const share = top.lines / c.lines;
      const away = !top.last || (now - +new Date(top.last)) / DAY > AWAY;
      const level = share >= 0.8 ? 2 : share >= 0.5 ? 1 : 0;
      return { ...c, share, away: away && level > 0 && !!top.last, level };
    }).sort((a, b) => b.level - a.level || Number(b.away) - Number(a.away) || b.lines - a.lines)
  );
  let one = $derived(rows.filter((r) => r.level === 2));
  let gone = $derived(rows.filter((r) => r.away));
  let shown = $derived(all ? rows : rows.slice(0, 12));
  const LEVEL = ['Shared', 'Mostly one person', 'One person'];
  const ICON = ['○', '◐', '●'];
  const pct = (v) => `${Math.round(v * 100)}%`;
</script>

{#snippet who(p)}{#if p.login}<a href="https://github.com/{p.login}" target="_blank" rel="noopener noreferrer">{p.name}</a>{:else}{p.name}{/if}{/snippet}

{#if !report}
  <p class="muted none">Loading…</p>
{:else if !rows.length}
  <p class="muted none">Not enough analysed work yet to judge.</p>
{:else}
  <div class="facts">
    <div><div class="big">{one.length} of {rows.length}</div><div class="muted small">components written at least 80%<br />by one person</div></div>
    <div><div class="big">{num(report.half)}</div><div class="muted small">{report.half === 1 ? 'person' : 'people'} wrote half of the recent code<br />({num(report.people)} took part)</div></div>
    <div><div class="big">{gone.length}</div><div class="muted small">components whose main author has not<br />committed for {AWAY} days</div></div>
  </div>
  <div class="scroll">
    <div class="wide"><table>
      <thead><tr><th>Component</th><th>Depends on</th><th>Main author</th><th class="share">Share</th><th>Next</th><th class="num">People</th><th>Last change</th></tr></thead>
      <tbody>
        {#each shown as r}
          <tr>
            <td>{r.component}{#if multi}<div class="muted small">{r.series}</div>{/if}</td>
            <td class="nowrap"><span class="lv{r.level}" aria-hidden="true">{ICON[r.level]}</span> {LEVEL[r.level]}</td>
            <td>{@render who(r.top[0])}{#if r.away}<div class="away small">⚠ last commit {day(r.top[0].last)}</div>{/if}</td>
            <td class="share"><div class="track"><div class="fill" style="width: {pct(r.share)}"></div></div><span class="num">{pct(r.share)}</span></td>
            <td class="small">{#each r.top.slice(1) as p, i}{#if i},{' '}{/if}{@render who(p)}{' '}{pct(p.lines / r.lines)}{:else}<span class="muted">nobody</span>{/each}</td>
            <td class="num">{num(r.people)}</td>
            <td class="nowrap">{day(r.last)}</td>
          </tr>
        {/each}
      </tbody>
    </table></div>
  </div>
  {#if rows.length > 12}<button class="more" onclick={() => (all = !all)}>{all ? 'Show fewer' : `Show all ${rows.length} components`}</button>{/if}
  <p class="muted small note">
    Who added source and test lines since {day(report.since)}, the last two years of work. At most 1,000 lines count per commit and component, so one import
    does not decide; moved files do not count; commits by an AI agent count for the person they name. This is about how well knowledge is spread, not about how much
    or how well anyone works: reviews, design and deleted code do not show up here.{#if report.small}{' '}{num(report.small)} components with very little change are left out.{/if}
  </p>
{/if}

<style>
  .facts { display: flex; flex-wrap: wrap; gap: 12px 48px; margin-bottom: 16px; }
  .big { font-size: 24px; font-weight: 650; }
  .small { font-size: 12px; }
  .none { margin: 0; }
  .note { margin: 14px 0 0; }
  .scroll { overflow-x: auto; }
  .share { min-width: 130px; white-space: nowrap; }
  .track { display: inline-block; width: 76px; height: 8px; border-radius: 4px; background: var(--grid); vertical-align: middle; margin-right: 8px; }
  .fill { height: 100%; border-radius: 4px; background: var(--series-1); }
  .lv2 { color: var(--danger); }
  .lv1 { color: var(--series-2); }
  .lv0 { color: var(--text-secondary); }
  .away { color: var(--danger); }
  .more { margin-top: 12px; font-size: 13px; padding: 5px 12px; }
</style>
