<script>
  import Delta from '$lib/Delta.svelte';
  import { page } from '$app/state';
  import { api } from '$lib/api.js';
  import { metricOf, num, day } from '$lib/fmt.js';

  let snap = $state(null);
  let error = $state('');
  let groupBy = $state('component');

  $effect(() => {
    api.snapshot(page.params.id).then((s) => (snap = s)).catch((e) => (error = e.message));
  });

  let groups = $derived.by(() => {
    if (!snap) return [];
    const m = new Map();
    for (const r of snap.stats) {
      const k = r[groupBy];
      const g = m.get(k) ?? { key: k, files: 0, code: 0, comment: 0, blank: 0, text: 0 };
      g.files += r.files; g.code += r.code; g.comment += r.comment; g.blank += r.blank; g.text += r.text ?? 0;
      m.set(k, g);
    }
    // ranked by all lines: docs are mostly prose, which is not counted as code
    return [...m.values()].map((g) => ({ ...g, lines: metricOf(g, 'lines') }))
      .sort((a, b) => b.lines - a.lines || b.files - a.files);
  });
  let maxLines = $derived(Math.max(1, ...groups.map((g) => g.lines)));

  // churn sections grouped with the same toggle as the LOC table
  let churnSections = $derived.by(() =>
    (snap?.churn ?? []).map((sec) => {
      const m = new Map();
      const tot = { la: 0, lr: 0, nc: 0, fa: 0, fr: 0, fm: 0, fmv: 0 };
      for (const r of sec.rows) {
        const k = r[groupBy];
        const g = m.get(k) ?? { key: k, la: 0, lr: 0, nc: 0, fa: 0, fr: 0, fm: 0, fmv: 0 };
        g.la += r.lines_added; g.lr += r.lines_removed; g.nc += r.net_code;
        g.fa += r.files_added; g.fr += r.files_removed; g.fm += r.files_modified; g.fmv += r.files_moved;
        m.set(k, g);
        for (const f of Object.keys(tot)) tot[f] += { la: r.lines_added, lr: r.lines_removed, nc: r.net_code, fa: r.files_added, fr: r.files_removed, fm: r.files_modified, fmv: r.files_moved }[f];
      }
      const rows = [...m.values()].filter((g) => g.la + g.lr + g.fa + g.fr + g.fm + g.fmv > 0)
        .sort((a, b) => b.la + b.lr - (a.la + a.lr));
      return { ...sec, rows, tot, max: Math.max(1, ...rows.map((g) => Math.max(g.la, g.lr))) };
    })
  );
  let total = $derived(groups.reduce((t, g) => t + g.code, 0));
  let totalLines = $derived(groups.reduce((t, g) => t + g.lines, 0));
  let hasText = $derived(groups.some((g) => g.text > 0));
</script>

<svelte:head><title>{snap?.ref ?? 'Snapshot'} · histoloc</title></svelte:head>

{#if error}
  <p class="card err">{error}</p>
{:else if snap}
  <p><button class="link" onclick={() => history.back()}>← back</button></p>
  <h1>{snap.ref} <span class="muted">· {snap.series}</span></h1>
  <p class="muted">{day(snap.at)} · commit <code>{snap.commit.slice(0, 12)}</code> · {num(total)} lines of code · {num(totalLines)} total lines with comments and blanks{hasText ? ' and text' : ''}</p>

  <div class="card">
    <div class="seg" role="group" aria-label="group by">
      {#each [['component', 'Component'], ['language', 'Language'], ['kind', 'Kind']] as [g, l]}
        <button class:on={groupBy === g} onclick={() => (groupBy = g)}>{l}</button>
      {/each}
    </div>
    <table>
      <thead><tr><th>{groupBy}</th><th class="bar-h">Total lines</th><th class="num">Total lines</th><th class="num">Code</th><th class="num">Comments</th><th class="num">Blank</th>{#if hasText}<th class="num">Text</th>{/if}<th class="num">Files</th></tr></thead>
      <tbody>
        {#each groups as g}
          <tr>
            <td>{g.key}</td>
            <td class="bar-c"><div class="bar" style="width: {(g.lines / maxLines) * 100}%"></div></td>
            <td class="num">{num(g.lines)}</td>
            <td class="num">{num(g.code)}</td>
            <td class="num">{num(g.comment)}</td>
            <td class="num">{num(g.blank)}</td>
            {#if hasText}<td class="num">{num(g.text)}</td>{/if}
            <td class="num">{num(g.files)}</td>
          </tr>
        {/each}
      </tbody>
    </table>
  </div>

  {#each churnSections as sec}
    <h2>
      {sec.kind === 'major' ? 'Compared with the previous major' : 'Changes since'}
      {#if sec.base_id}<a href="/s/{sec.base_id}">{sec.base_ref}</a>{/if}
    </h2>
    <div class="card">
      <p class="muted sum">
        <Delta v={sec.tot.la} kind="add" /> / <Delta v={sec.tot.lr} kind="del" /> lines · net code <Delta v={sec.tot.nc} kind="net" /> ·
        files {num(sec.tot.fa)} added, {num(sec.tot.fr)} removed, {num(sec.tot.fm)} modified{#if sec.tot.fmv}, {num(sec.tot.fmv)} moved{/if}
      </p>
      {#if sec.rows.length}
        <table>
          <thead><tr><th>{groupBy}</th><th class="bar-h">Added / removed</th><th class="num">Added</th><th class="num">Removed</th><th class="num">Net code</th><th class="num">Files +/−/~</th></tr></thead>
          <tbody>
            {#each sec.rows as g}
              <tr>
                <td>{g.key}</td>
                <td class="bar-c">
                  <div class="bar add" style="width: {(g.la / sec.max) * 100}%"></div>
                  <div class="bar del" style="width: {(g.lr / sec.max) * 100}%"></div>
                </td>
                <td class="num"><Delta v={g.la} kind="add" /></td>
                <td class="num"><Delta v={g.lr} kind="del" /></td>
                <td class="num"><Delta v={g.nc} kind="net" /></td>
                <td class="num">{g.fa}/{g.fr}/{g.fm}{#if g.fmv} <span class="muted">({g.fmv} moved)</span>{/if}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <p class="muted">No changes.</p>
      {/if}
    </div>
  {/each}

  <details class="card metrics">
    <summary>Scan metrics</summary>
    <pre>{JSON.stringify(snap.metrics, null, 2)}</pre>
  </details>
{:else}
  <p class="muted">Loading…</p>
{/if}

<style>
  h1 { margin: 0; font-size: 24px; }
  .link { border: 0; background: none; padding: 0; color: var(--accent); }
  .err { color: var(--danger); }
  .seg { display: inline-flex; margin-bottom: 10px; }
  .seg button { border-radius: 0; margin-left: -1px; padding: 5px 11px; font-size: 13px; }
  .seg button:first-child { border-radius: 7px 0 0 7px; }
  .seg button:last-child { border-radius: 0 7px 7px 0; }
  .seg button.on { background: var(--text-primary); color: var(--surface-1); border-color: var(--text-primary); }
  .bar-h { width: 30%; }
  .bar-c { padding-right: 0; }
  .bar { height: 10px; background: var(--series-1); border-radius: 0 4px 4px 0; min-width: 1px; }
  .bar.add, .bar.del { height: 6px; }
  .bar.del { background: #ec4647; margin-top: 2px; }
  @media (prefers-color-scheme: dark) { .bar.del { background: #eb6263; } }
  h2 { font-size: 16px; margin: 28px 0 10px; }
  .sum { margin: 0 0 10px; }
  .metrics { margin-top: 16px; }
  pre { font-size: 12px; overflow: auto; }
</style>
