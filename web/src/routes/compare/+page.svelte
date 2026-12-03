<script>
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { api } from '$lib/api.js';
  import { num, day } from '$lib/fmt.js';
  import CompareChart from '$lib/CompareChart.svelte';

  const MAX = 3; // lines cross, and only three colours stay apart for everyone
  const DAY = 86400000;

  let projects = $state([]);
  let loaded = $state({}); // slug -> timeline | {error}
  let other = $state('');
  let error = $state('');
  let copied = $state(false);

  let slugs = $derived([...new Set(page.url.searchParams.getAll('p').map((s) => s.replace(/^\/+|\/+$/g, '')).filter(Boolean))].slice(0, MAX));
  let fromStart = $derived(page.url.searchParams.get('from') === 'start');
  let own = $derived(page.url.searchParams.get('count') === 'own');
  let timelines = $derived(slugs.map((s) => loaded[s]).filter((t) => t?.points));
  let waiting = $derived(slugs.some((s) => !loaded[s]));

  api.projects().then((p) => (projects = p)).catch((e) => (error = e.message));
  $effect(() => {
    for (const s of slugs) {
      if (s in loaded) continue;
      loaded[s] = null;
      api.timeline(s).then((t) => (loaded[s] = t)).catch((e) => (loaded[s] = { error: e.message }));
    }
  });

  // the address is the comparison, so it can be shared as it is
  function open(list, opts = {}) {
    const q = new URLSearchParams(list.map((s) => ['p', s]));
    if (opts.fromStart ?? fromStart) q.set('from', 'start');
    if (opts.own ?? own) q.set('count', 'own');
    goto(`/compare?${q}`, { keepFocus: true, noScroll: true });
  }
  const add = (s) => s && !slugs.includes(s) && open([...slugs, s]);
  async function addOther(e) {
    e.preventDefault();
    error = '';
    const s = other.trim().replace(/^https?:\/\/(www\.)?/, '').replace(/(\.git)?\/*$/, '').toLowerCase();
    try {
      await api.resolve(s);
      other = '';
      add(s);
    } catch {
      error = 'This repository is not on histoloc yet. Add it on the front page first.';
    }
  }
  async function share() {
    try {
      await navigator.clipboard.writeText(location.href);
      copied = true;
      setTimeout(() => (copied = false), 2000);
    } catch {}
  }

  const size = (p) => (own ? p.src + p.tests : p.code);
  function growth(t, days) {
    const cut = Date.now() - days * DAY;
    const before = t.points.findLast((p) => +new Date(p.at) <= cut);
    if (!before || !size(before)) return null;
    return (100 * (size(t.points.at(-1)) - size(before))) / size(before);
  }
  const pct = (v) => (v === null ? '–' : `${v < 0 ? '−' : '+'}${Math.abs(v).toFixed(Math.abs(v) < 10 ? 1 : 0)}%`);
  const share100 = (p) => (p.src + p.tests ? `${Math.round((100 * p.tests) / (p.src + p.tests))}%` : '–');
</script>

<svelte:head><title>{timelines.length ? timelines.map((t) => t.name).join(' vs ') + ': lines of code' : 'Compare projects · histoloc'}</title></svelte:head>

<div class="head">
  <h1>{timelines.length ? timelines.map((t) => t.name).join(' vs ') : 'Compare projects'}</h1>
  {#if timelines.length > 1}<button onclick={share}>{copied ? 'Link copied' : 'Copy link'}</button>{/if}
</div>

<div class="card pick">
  {#each slugs as s, i}
    <span class="chip"><i style="background: var(--series-{i + 1})"></i>{loaded[s]?.name ?? s}<button onclick={() => open(slugs.filter((x) => x !== s))} aria-label="Remove {loaded[s]?.name ?? s}">×</button></span>
  {/each}
  {#if slugs.length < MAX}
    <select aria-label="Add a project" onchange={(e) => { add(e.currentTarget.value); e.currentTarget.value = ''; }}>
      <option value="">Add a project…</option>
      {#each projects.filter((p) => !slugs.includes(p.slug)) as p}<option value={p.slug}>{p.name}</option>{/each}
    </select>
    <form onsubmit={addOther}><input bind:value={other} placeholder="or github.com/owner/repo" aria-label="Another repository" /><button disabled={!other.trim()}>Add</button></form>
  {:else}
    <span class="muted small">Up to {MAX} projects.</span>
  {/if}
</div>
{#if error}<p class="err" role="alert">{error}</p>{/if}
{#each slugs as s}{#if loaded[s]?.error}<p class="err" role="alert">{s}: {loaded[s].error}</p>{/if}{/each}

{#if slugs.length}
  <div class="card">
    <div class="controls">
      <div class="seg" role="group" aria-label="time">
        <button class:on={!fromStart} onclick={() => open(slugs, { fromStart: false })}>By date</button>
        <button class:on={fromStart} onclick={() => open(slugs, { fromStart: true })}>From day one</button>
      </div>
      <div class="seg" role="group" aria-label="code">
        <button class:on={!own} onclick={() => open(slugs, { own: false })}>All code</button>
        <button class:on={own} onclick={() => open(slugs, { own: true })}>Source + tests</button>
      </div>
    </div>
    <CompareChart {timelines} metric={own ? 'own' : 'code'} {fromStart} />
    {#if waiting}<p class="muted small">Loading…</p>{/if}
  </div>

  {#if timelines.length}
    <h2>Today</h2>
    <div class="card scroll">
      <table>
        <thead><tr><th></th>{#each timelines as t}<th class="num"><a href="/p/{t.slug}">{t.name}</a></th>{/each}</tr></thead>
        <tbody>
          {#each [
            [own ? 'Code (source + tests)' : 'Lines of code', (t) => num(t.points.length ? size(t.points.at(-1)) : 0)],
            ['Files', (t) => num(t.latest.files)],
            ['Tests, share of source + tests', (t) => (t.points.length ? share100(t.points.at(-1)) : '–')],
            ['Growth in 30 days', (t) => (t.points.length ? pct(growth(t, 30)) : '–')],
            ['Growth in 12 months', (t) => (t.points.length ? pct(growth(t, 365)) : '–')],
            ['First snapshot', (t) => (t.points.length ? day(t.points[0].at) : '–')]
          ] as [label, f]}
            <tr><td>{label}</td>{#each timelines as t}<td class="num">{f(t)}</td>{/each}</tr>
          {/each}
        </tbody>
      </table>
    </div>
    <p class="muted small">Code excludes comments and blank lines. "All code" includes vendored, example and generated files. More code is not better code.</p>
  {/if}
{:else}
  <p class="muted">Choose up to three projects, or start with <a href="/compare?p=laravel&p=github.com%2Flaravel%2Frust&p=github.com%2Flaravel%2Fgo">Laravel, Laravel Rust and Laravel Go</a>.</p>
{/if}

<style>
  .head { display: flex; justify-content: space-between; align-items: center; gap: 12px; margin: 8px 0 12px; }
  h1 { margin: 0; font-size: 26px; }
  h2 { font-size: 16px; margin: 28px 0 10px; }
  .pick { display: flex; flex-wrap: wrap; gap: 10px; align-items: center; margin-bottom: 12px; padding: 12px 16px; }
  .chip { display: inline-flex; align-items: center; gap: 8px; border: 1px solid var(--border); border-radius: 7px; padding: 4px 6px 4px 10px; font-size: 14px; }
  .chip i { width: 10px; height: 10px; border-radius: 2px; }
  .chip button { border: 0; background: none; padding: 0 6px; font-size: 16px; line-height: 1; color: var(--text-secondary); }
  select, input { font: inherit; font-size: 14px; padding: 6px 10px; border-radius: 7px; border: 1px solid var(--border); background: var(--surface-0); color: var(--text-primary); }
  form { display: inline-flex; gap: 6px; }
  form button { padding: 5px 12px; font-size: 14px; }
  .controls { display: flex; gap: 12px; flex-wrap: wrap; margin-bottom: 12px; }
  .seg { display: inline-flex; }
  .seg button { border-radius: 0; margin-left: -1px; padding: 5px 11px; font-size: 13px; }
  .seg button:first-child { border-radius: 7px 0 0 7px; }
  .seg button:last-child { border-radius: 0 7px 7px 0; }
  .seg button.on { background: var(--text-primary); color: var(--surface-1); border-color: var(--text-primary); }
  .scroll { overflow-x: auto; }
  .small { font-size: 12px; }
  .err { color: var(--danger); }
</style>
