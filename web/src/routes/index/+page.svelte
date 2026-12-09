<script>
  import { api } from '$lib/api.js';
  import { num, short } from '$lib/fmt.js';
  import Delta from '$lib/Delta.svelte';

  let report = $state(null);
  let loading = $state(true);
  let error = $state('');

  const pct = (v) => `${(100 * v).toFixed(1)}%`;

  $effect(() => {
    api.index().then((r) => (report = r)).catch((e) => (error = e.message)).finally(() => (loading = false));
  });
</script>

<svelte:head><title>Weekly LOC Index · histoloc</title></svelte:head>

<div class="head">
  <a href="/">← All projects</a>
  <h1>Weekly LOC Index</h1>
  <p class="muted">Projects ranked by net code of their commits in the last 7 days: code lines added − code lines deleted. Only real code counts: comments, blank lines, text and docs do not. Last week's rank uses the 7 days before.</p>
</div>

{#if error}
  <p class="card err">{error}</p>
{:else}
  <div class="card">
    <table>
      <thead>
        <tr>
          <th class="num">This week</th>
          <th class="num">Last week</th>
          <th>Change</th>
          <th>Project</th>
          <th class="num">Rating</th>
          <th class="num">Code added</th>
          <th class="num">Code deleted</th>
          <th class="num">Net code</th>
          <th class="num">Last week net</th>
          <th class="num">Total LOC</th>
        </tr>
      </thead>
      <tbody>
        {#each report?.items ?? [] as it}
          <tr>
            <td class="num"><b>{it.rank}</b></td>
            <td class="num muted">{it.prev_rank}</td>
            <td class="chg">
              {#if it.change > 0}
                <span class="up">▲ {it.change}</span>
              {:else if it.change < 0}
                <span class="down">▼ {Math.abs(it.change)}</span>
              {:else}
                <span class="muted">–</span>
              {/if}
            </td>
            <td><a href="/p/{it.slug}">{it.name}</a>{#if it.pending}<span class="muted pend" title="Some commits of these two weeks are still being counted"> · counting…</span>{/if}</td>
            <td class="num">{it.share > 0 ? pct(it.share) : '–'}</td>
            <td class="num"><Delta v={it.added} kind="add" /></td>
            <td class="num"><Delta v={it.deleted} kind="del" /></td>
            <td class="num"><b><Delta v={it.gain} kind="net" /></b></td>
            <td class="num muted"><Delta v={it.prev_gain} kind="net" /></td>
            <td class="num">{short(it.code)}</td>
          </tr>
        {:else}
          <tr><td colspan="10" class="muted">{loading ? 'Loading…' : 'No projects yet.'}</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<style>
  .head { margin-bottom: 18px; }
  .head h1 { margin: 6px 0 4px; font-size: 24px; }
  .head p { margin: 0; }
  .chg { white-space: nowrap; font-variant-numeric: tabular-nums; font-weight: 600; }
  .up { color: var(--diff-add, #1a7f37); }
  .down { color: var(--danger, #b71c1c); }
  .pend { font-size: 12px; }
  .err { color: var(--danger); }
</style>
