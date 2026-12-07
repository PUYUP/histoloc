<script>
  import { api } from '$lib/api.js';
  import { num, short } from '$lib/fmt.js';
  import Delta from '$lib/Delta.svelte';

  let orgs = $state([]);
  let loading = $state(true);
  let error = $state('');

  const pct = (v) => `${(100 * v).toFixed(1)}%`;

  $effect(() => {
    api.orgs().then((r) => (orgs = r)).catch((e) => (error = e.message)).finally(() => (loading = false));
  });
</script>

<svelte:head><title>Portfolios · histoloc</title></svelte:head>

<div class="head">
  <a href="/">← All projects</a>
  <h1>Organizations &amp; Portfolios</h1>
  <p class="muted">Aggregate code size, test share, and recent activity per organization</p>
</div>

{#if error}
  <p class="card err">{error}</p>
{:else}
  <div class="card">
    <table>
      <thead>
        <tr>
          <th>Organization</th>
          <th class="num">Projects</th>
          <th class="num">Total code</th>
          <th class="num">Test share</th>
          <th class="num">Commits (30d)</th>
          <th class="num">Net (30d)</th>
        </tr>
      </thead>
      <tbody>
        {#each orgs as o}
          <tr>
            <td><a href="/org/{o.org}">{o.org}</a></td>
            <td class="num">{num(o.projects)}</td>
            <td class="num">{short(o.code)}</td>
            <td class="num">{pct(o.test_share)}</td>
            <td class="num">{num(o.commits_30d)}</td>
            <td class="num"><Delta v={o.net_30d} kind="net" /></td>
          </tr>
        {:else}
          <tr><td colspan="6" class="muted">{loading ? 'Loading…' : 'No organizations yet.'}</td></tr>
        {/each}
      </tbody>
    </table>
  </div>
{/if}

<style>
  .head { margin-bottom: 18px; }
  .head h1 { margin: 6px 0 4px; font-size: 24px; }
  .head p { margin: 0; }
  .err { color: var(--danger); }
</style>
