<script>
  import { api } from './api.js';
  import { num } from './fmt.js';

  let { pid, multi = false } = $props();

  let years = $state(0); // 0 = the server's choice: 10, or what the project's age allows
  let sort = $state('lines');
  let range = $state(null); // a period of one's own: {from: '2008-01', to: '2010-12'}
  let r = $state(null);
  let failed = $state(false);
  let loading = $state(false);
  let seq = 0;

  $effect(() => {
    const mine = ++seq;
    loading = true;
    api.survivors(pid, range ? { ...range, sort } : { years, sort }).then((x) => {
      if (mine !== seq) return;
      r = x;
      failed = false;
    }).catch(() => mine === seq && (failed = true)).finally(() => mine === seq && (loading = false));
  });

  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  const ym = (t) => new Date(t).toISOString().slice(0, 7);
  let yearList = $derived.by(() => {
    if (!r) return [];
    const first = new Date(r.first).getUTCFullYear();
    return Array.from({ length: new Date().getUTCFullYear() - first + 1 }, (_, i) => first + i);
  });
  // starts with the period on show, so that it can be narrowed down
  function custom() {
    if (range) return;
    const last = new Date(r.before);
    last.setUTCMonth(last.getUTCMonth() - 1);
    range = { from: ym(r.from), to: ym(last) };
  }
  function set(end, part, value) {
    const [y, m] = range[end].split('-');
    const next = { ...range, [end]: part === 'y' ? `${value}-${m}` : `${y}-${value}` };
    if (next.from > next.to) next[end === 'from' ? 'to' : 'from'] = next[end]; // the other end comes along
    range = next;
  }
  const month = (t) => new Date(t).toLocaleDateString('en', { month: 'short', year: 'numeric', timeZone: 'UTC' });
  const pct = (a, b) => (b ? (a && a / b < 0.001 ? '<0.1%' : `${((100 * a) / b).toFixed(a / b < 0.1 ? 1 : 0)}%`) : '–');
  const lines = (f) => (f.from === f.to ? `line ${num(f.from)}` : `lines ${num(f.from)}–${num(f.to)}`);
</script>

{#snippet pickMonth(end, label)}
  <span class="pick">{label}
    <select aria-label="{label} month" value={range[end].slice(5)} onchange={(e) => set(end, 'm', e.currentTarget.value)}>
      {#each MON as m, i}<option value={String(i + 1).padStart(2, '0')}>{m}</option>{/each}
    </select>
    <select aria-label="{label} year" value={range[end].slice(0, 4)} onchange={(e) => set(end, 'y', e.currentTarget.value)}>
      {#each yearList as y}<option value={String(y)}>{y}</option>{/each}
    </select>
  </span>
{/snippet}
{#snippet code(f)}
  {@const rows = f.code.split('\n')}
  {@const more = f.to - f.from + 1 - rows.length}
  <div class="code" role="group" aria-label="{f.path}, {lines(f)}">
    {#each rows as row, i}<div class="row"><span class="no" aria-hidden="true">{f.from + i}</span><code>{row || ' '}</code></div>{/each}
    {#if more > 0}<div class="row"><span class="no"></span><span class="muted more">{@render link(f.url, `${num(more)} more ${more === 1 ? 'line' : 'lines'}`)}</span></div>{/if}
  </div>
{/snippet}
{#snippet link(url, text)}{#if url}<a href={url} target="_blank" rel="noopener noreferrer">{text}</a>{:else}{text}{/if}{/snippet}

{#if r && (r.years || r.custom)}
  <div class="surviving">
    <h4>Surviving code</h4>
    <div class="controls">
      <div class="seg" role="group" aria-label="age">
        {#each r.options as y}<button class:on={!range && r.years === y} aria-pressed={!range && r.years === y} onclick={() => { range = null; years = y; }}>{y}+ {y === 1 ? 'year' : 'years'}</button>{/each}<button class:on={!!range} aria-pressed={!!range} onclick={custom}>Custom</button>
      </div>
      <div class="seg" role="group" aria-label="sort files">
        <button class:on={sort === 'lines'} aria-pressed={sort === 'lines'} onclick={() => (sort = 'lines')}>Most old code</button>
        <button class:on={sort === 'oldest'} aria-pressed={sort === 'oldest'} onclick={() => (sort = 'oldest')}>Oldest first</button>
      </div>
    </div>

    {#if range}<div class="range">{@render pickMonth('from', 'Written from')} {@render pickMonth('to', 'to')}</div>{/if}

    <div class:stale={loading} aria-busy={loading}>
    <div class="facts">
      <div><div class="big">{num(r.old)}</div><div class="muted small">lines written {r.custom ? `${month(r.from)} – ${month(new Date(+new Date(r.before) - 864e5))}` : `before ${month(r.before)}`}<br />are still here, unchanged</div></div>
      <div><div class="big">{pct(r.old, r.lines)}</div><div class="muted small">of today's source and tests,<br />in {num(r.files)} {r.files === 1 ? 'file' : 'files'}</div></div>
      {#if r.oldest}
        <div class="oldest">
          <div class="big">{month(r.oldest.month)}</div>
          <div class="muted small">the oldest block {r.custom ? 'of that time ' : ''}still standing: {@render link(r.oldest.url, `${r.oldest.path}, ${lines(r.oldest)}`)}{#if r.oldest.author}<br />by {r.oldest.author}{#if r.oldest.title}{' '}in {@render link(r.oldest.commit, `“${r.oldest.title}”`)}{/if}{/if}</div>
        </div>
      {/if}
    </div>

    {#if r.oldest?.code}<div class="hero">{@render code(r.oldest)}</div>{/if}

    {#if r.list.length}
      <div class="scroll">
        <table>
          <thead><tr><th>File</th><th class="num">{r.custom ? 'Lines of that time' : `Lines ${r.years}+ years old`}</th><th class="num">Of the file</th><th>Oldest block</th></tr></thead>
          <tbody>
            {#each r.list as f (`${f.series}:${f.path}`)}
              <tr>
                <td class="path">{f.path}{#if multi}<div class="muted small">{f.series}</div>{/if}</td>
                <td class="num">{num(f.old)}</td>
                <td class="num">{pct(f.old, f.lines)}</td>
                <td class="block">{month(f.month)} · {@render link(f.url, lines(f))}{#if f.title}<div class="muted small">{@render link(f.commit, f.title)}{f.author ? ` · ${f.author}` : ''}</div>{/if}{#if f.code}<details><summary>Show the code</summary>{@render code(f)}</details>{/if}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {/if}
    {#if !r.old}<p class="muted">Nothing from that time is left.</p>{/if}
    </div>
    <p class="muted small note">
      Unchanged means not a character of the line was touched since; moved or reformatted lines count as new, so there is more old code than this. Whether it still runs, history cannot tell.
    </p>
  </div>
{:else if failed && !r}
  <p class="muted small note">The list of surviving code could not be loaded.</p>
{/if}

<style>
  .surviving { margin-top: 28px; padding-top: 18px; border-top: 1px solid var(--border); }
  h4 { margin: 0 0 10px; font-size: 15px; }
  .controls { display: flex; gap: 12px; flex-wrap: wrap; margin-bottom: 16px; }
  .seg { display: inline-flex; }
  .seg button { border-radius: 0; margin-left: -1px; padding: 5px 11px; font-size: 13px; }
  .seg button:first-child { border-radius: 7px 0 0 7px; }
  .seg button:last-child { border-radius: 0 7px 7px 0; }
  .seg button:only-child { border-radius: 7px; }
  .seg button.on { background: var(--text-primary); color: var(--surface-1); border-color: var(--text-primary); }
  .range { display: flex; flex-wrap: wrap; gap: 8px 14px; margin: -4px 0 16px; font-size: 13px; }
  .pick { display: inline-flex; align-items: center; gap: 6px; }
  select { font: inherit; padding: 5px 8px; border-radius: 7px; border: 1px solid var(--border); background: var(--surface-1); color: var(--text-primary); }
  .stale { opacity: .45; }
  .facts { display: flex; flex-wrap: wrap; gap: 12px 48px; margin-bottom: 18px; }
  .oldest { flex: 1 1 280px; min-width: 0; overflow-wrap: anywhere; }
  .big { font-size: 24px; font-weight: 650; }
  .small { font-size: 12px; }
  .note { margin: 14px 0 0; }
  .scroll { overflow: auto; max-height: 420px; }
  .hero { margin: -4px 0 20px; max-width: 820px; }
  .code { overflow-x: auto; padding: 10px 0; border: 1px solid var(--border); border-radius: 8px; background: var(--surface-0); font-size: 12.5px; line-height: 1.55; }
  .row { display: flex; width: max-content; min-width: 100%; }
  .no { flex: none; width: 52px; padding-right: 14px; box-sizing: border-box; text-align: right; color: var(--text-secondary); user-select: none; font: inherit; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
  code { white-space: pre; tab-size: 4; padding-right: 14px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
  .more { font-size: 12px; }
  details { margin-top: 4px; font-size: 12px; }
  summary { cursor: pointer; color: var(--text-secondary); }
  details .code { margin-top: 6px; max-width: min(520px, 70vw); font-size: 12px; }
  .path { min-width: 200px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12.5px; word-break: break-all; }
  .block { min-width: 200px; }
  @media (max-width: 560px) { .seg button { padding: 5px 8px; } .controls .seg:first-child { flex-wrap: wrap; } }
</style>
