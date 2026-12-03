<script>
  import { api } from './api.js';
  import { num, day } from './fmt.js';
  import Delta from './Delta.svelte';

  /**
   * What is behind one bar of the activity and churn charts.
   * list: 'activity/commits' | 'activity/people' | 'churn/commits', at: first day of the period,
   * label: its name, query: what the chart was asked with
   */
  let { pid, list, at, label, query, showSeries = false, onclose } = $props();

  let what = $derived(list.split('/')[1]);
  let dialog;
  let rows = $state([]);
  let total = $state(null);
  let loading = $state(false);
  let error = $state('');

  async function more() {
    if (loading) return;
    loading = true;
    error = '';
    try {
      const r = await api.behind(pid, list, { ...query, at: day(at), offset: rows.length });
      if (total === null || r[what].length) total = r.total;
      if (!r[what].length) total = rows.length; // nothing left, whatever was said before
      rows = [...rows, ...r[what]];
    } catch (e) {
      error = e.message;
    }
    loading = false;
  }

  $effect(() => {
    dialog.showModal();
    document.documentElement.style.overflow = 'hidden'; // the page behind stays where it is
    return () => (document.documentElement.style.overflow = '');
  });
  more(); // the component is made anew for every bar

  const names = (c) => [c.author, ...(c.co_authors ?? [])];
</script>

<!-- a click on the backdrop has the dialog itself as its target -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<dialog bind:this={dialog} {onclose} onclick={(e) => e.target === dialog && dialog.close()} aria-labelledby="activity-title">
  <div class="box">
    <div class="top">
      <div>
        <h2 id="activity-title">{what === 'commits' ? 'Commits' : 'Active contributors'} · {label}</h2>
        <div class="muted small" role="status">{total === null ? (error ? '' : 'Loading…') : what === 'commits' ? `${num(total)} ${total === 1 ? 'commit' : 'commits'}, newest first · lines count ${query.kinds.split(',').length === 5 ? 'all files' : query.kinds.replaceAll(',', ', ')}` : `${num(total)} ${total === 1 ? 'person' : 'people'}, most commits first`}</div>
      </div>
      <button onclick={() => dialog.close()} aria-label="Close">✕</button>
    </div>
    <div class="list">
      {#if what === 'commits'}
        <ul>
          {#each rows as c}
            <li>
              <svelte:element this={c.url ? 'a' : 'div'} class="row" href={c.url || undefined} target={c.url ? '_blank' : undefined} rel={c.url ? 'noopener noreferrer' : undefined}>
                <span class="title">{c.title || c.sha.slice(0, 10)}</span>
                <span class="muted small">{names(c).slice(0, 3).join(', ')}{names(c).length > 3 ? ` and ${names(c).length - 3} more` : ''} · {day(c.at)} · <code>{c.sha.slice(0, 7)}</code>{showSeries ? ` · ${c.series}` : ''}{' · '}<Delta v={c.added} kind="add" /> <Delta v={c.removed} kind="del" /></span>
              </svelte:element>
            </li>
          {/each}
        </ul>
      {:else}
        <ul>
          {#each rows as p}
            <li>
              <svelte:element this={p.login ? 'a' : 'div'} class="row person" href={p.login ? `https://github.com/${p.login}` : undefined} target={p.login ? '_blank' : undefined} rel={p.login ? 'noopener noreferrer' : undefined}>
                <span class="who"><span class="title">{p.name}</span>{#if p.login}<span class="muted small">@{p.login}</span>{/if}{#if p.ai}<span class="tag" title="AI coding agent">AI</span>{/if}{#if p.bot}<span class="tag">bot</span>{/if}</span>
                <span class="muted small num">{num(p.commits)} {p.commits === 1 ? 'commit' : 'commits'}</span>
              </svelte:element>
            </li>
          {/each}
        </ul>
      {/if}
      {#if error}<p class="err">{error}</p>{/if}
      {#if error || (total !== null && rows.length < total)}
        <p class="more"><button onclick={more} disabled={loading}>{loading ? 'Loading…' : error ? 'Try again' : `Show more (${num(total - rows.length)} left)`}</button></p>
      {/if}
      {#if what === 'people' && rows.some((p) => !p.login && !p.ai && !p.bot)}
        <p class="muted small foot">Names without a link: GitHub does not connect their commits to an account.</p>
      {/if}
    </div>
  </div>
</dialog>

<style>
  dialog {
    width: min(680px, calc(100vw - 32px)); max-height: min(720px, calc(100dvh - 48px)); padding: 0; overflow: hidden;
    border: 1px solid var(--border); border-radius: 12px; background: var(--surface-1); color: var(--text-primary);
  }
  dialog::backdrop { background: rgb(0 0 0 / .45); }
  .box { display: flex; flex-direction: column; max-height: inherit; }
  .top { display: flex; justify-content: space-between; align-items: flex-start; gap: 12px; padding: 16px 20px 12px; border-bottom: 1px solid var(--border); }
  .top button { padding: 4px 10px; }
  h2 { margin: 0 0 2px; font-size: 17px; }
  .small { font-size: 12px; }
  .list { overflow-y: auto; overscroll-behavior: contain; }
  ul { list-style: none; margin: 0; padding: 0; }
  li { border-bottom: 1px solid var(--border); }
  .row { display: flex; flex-direction: column; gap: 2px; padding: 9px 20px; font-size: 14px; color: inherit; }
  .person { flex-direction: row; justify-content: space-between; align-items: baseline; gap: 12px; }
  .who { display: inline-flex; flex-wrap: wrap; align-items: baseline; column-gap: 6px; }
  .title { overflow-wrap: anywhere; }
  a.row .title { color: var(--accent); }
  a.row:hover { background: var(--surface-0); text-decoration: none; }
  a.row:hover .title { text-decoration: underline; }
  a.row:focus-visible { outline: 2px solid var(--accent); outline-offset: -2px; }
  .tag { font-size: 11px; color: var(--text-secondary); border: 1px solid var(--border); border-radius: 4px; padding: 0 4px; }
  .more { text-align: center; margin: 14px 0; }
  .foot { padding: 0 20px; }
  .err { color: var(--danger); padding: 0 20px; }
</style>
