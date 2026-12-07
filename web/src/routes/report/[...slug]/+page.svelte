<script>
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { api } from '$lib/api.js';
  import { findings, handWritten, RULES } from '$lib/report.js';
  import CompareChart from '$lib/CompareChart.svelte';

  const L = {
    en: {
      report: 'Code report', date: 'Report of', upto: 'Code up to', print: 'Print or save as PDF', full: 'All statistics', loading: 'Putting the report together…',
      short: 'In short', none: 'Not enough has been analysed yet for a report.', risk: 'Risk', watch: 'Look into', good: 'Good', info: 'Good to know', ask: 'Ask the team:',
      counts: (r, w) => (r + w === 0 ? 'Nothing in the statistics stands out as a risk.' : `${r ? `${r} ${r === 1 ? 'risk' : 'risks'}` : ''}${r && w ? ' and ' : ''}${w ? `${w} ${w === 1 ? 'point' : 'points'} to look into` : ''}, from the history of the code.`),
      grown: 'How it has grown', grownNote: 'Lines of code, without comments and blank lines.',
      tech: 'For your technical adviser', parts: 'Parts of the code and who wrote them', part: 'Part', main: 'Main author', share: 'Share', people: 'People', lastc: 'Last commit of main author',
      hot: 'Files changed most often in the last 12 months', file: 'File', changes: 'Changes', partsNote: 'Source and test lines added in the last two years of work, at most 1,000 per change and part. The largest ten parts are shown.',
      hotNote: 'A file that keeps changing is where work goes: the heart of the product, or something that never gets right.',
      limits: 'What this report cannot tell',
      limitsText: ['It is computed from the history of the code alone. Nobody has read the code.', 'It says nothing about quality, security, licences, the product or the people. Use it to decide what to ask, not as a verdict.',
        'Who wrote a part is not who understands it best: reviews, design and advice leave no trace in the code.'],
      rules: `How points are marked: one person wrote two thirds of the recent code, or at least ${100 * RULES.onePerson}% of parts that make up half of it (risk); one person wrote a third, such parts make up a fifth, or fewer than three people wrote half of it (look into); the main author of parts with at least ${100 * RULES.awayShare}% of it has been away for ${RULES.awayDays} days; no change for ${RULES.idleDays} days; less than ${100 * RULES.fewTests}% tests.`,
      eng: 'Engineering practices', sizeLabel: 'Median change size', p90Label: '90th percentile', giantLabel: 'Changes over 1,000 lines', testNewLabel: 'Tests added vs src added', simpLabel: 'Simplification weeks', bench: 'Compared to public projects',
      made: 'Made with'
    },
    id: {
      report: 'Laporan kode', date: 'Laporan tanggal', upto: 'Kode sampai', print: 'Cetak atau simpan PDF', full: 'Semua statistik', loading: 'Menyusun laporan…',
      short: 'Ringkasan', none: 'Belum cukup data untuk membuat laporan.', risk: 'Risiko', watch: 'Perlu dicek', good: 'Baik', info: 'Perlu diketahui', ask: 'Tanyakan ke tim:',
      counts: (r, w) => (r + w === 0 ? 'Tidak ada yang menonjol sebagai risiko dari statistiknya.' : `${r ? `${r} risiko` : ''}${r && w ? ' dan ' : ''}${w ? `${w} hal yang perlu dicek` : ''}, berdasarkan sejarah kodenya.`),
      grown: 'Pertumbuhannya', grownNote: 'Baris kode, tanpa komentar dan baris kosong.',
      tech: 'Untuk penasihat teknis Anda', parts: 'Bagian-bagian kode dan penulisnya', part: 'Bagian', main: 'Penulis utama', share: 'Porsi', people: 'Orang', lastc: 'Commit terakhir penulis utama',
      hot: 'File yang paling sering diubah dalam 12 bulan terakhir', file: 'File', changes: 'Perubahan', partsNote: 'Baris kode dan pengujian yang ditambahkan dalam dua tahun terakhir pengerjaannya, paling banyak 1.000 per perubahan per bagian. Yang ditampilkan sepuluh bagian terbesar.',
      hotNote: 'File yang terus berubah menunjukkan ke mana tenaga tercurah: bisa inti produknya, bisa juga bagian yang tidak pernah beres.',
      limits: 'Yang tidak bisa dijawab laporan ini',
      limitsText: ['Laporan ini dihitung dari sejarah kode saja. Tidak ada yang membaca isi kodenya.', 'Laporan ini tidak menilai kualitas, keamanan, lisensi, produk, atau orangnya. Gunakan untuk menentukan apa yang perlu ditanyakan, bukan sebagai vonis.',
        'Penulis sebuah bagian belum tentu orang yang paling memahaminya, karena ulasan, rancangan, dan saran tidak terekam di kode.'],
      rules: `Cara menandai: satu orang menulis dua pertiga kode terbaru, atau paling sedikit ${100 * RULES.onePerson}% dari bagian-bagian yang mencakup separuhnya (risiko); satu orang menulis sepertiga, bagian seperti itu mencakup seperlima, atau kurang dari tiga orang menulis separuhnya (perlu dicek); penulis utama dari bagian yang mencakup paling sedikit ${100 * RULES.awayShare}% tidak aktif ${RULES.awayDays} hari; tidak ada perubahan selama ${RULES.idleDays} hari; pengujian kurang dari ${100 * RULES.fewTests}%.`,
      eng: 'Praktik rekayasa', sizeLabel: 'Median ukuran perubahan', p90Label: 'Persentil ke-90', giantLabel: 'Perubahan > 1.000 baris', testNewLabel: 'Tes baru dibanding src baru', simpLabel: 'Minggu penyederhanaan', bench: 'Dibandingkan proyek publik',
      made: 'Dibuat dengan'
    }
  };
  const ICON = { risk: '●', watch: '▲', good: '✓', info: 'i' };

  let data = $state(null);
  let error = $state('');
  let lang = $derived(page.url.searchParams.get('lang') === 'id' || (!page.url.searchParams.has('lang') && navigator.language?.startsWith('id')) ? 'id' : 'en');
  let t = $derived(L[lang]);
  let list = $derived(data ? findings(data, lang) : []);
  let count = (l) => list.filter((f) => f.level === l).length;
  const num = (n) => new Intl.NumberFormat(lang).format(n);
  const date = (d) => new Intl.DateTimeFormat(lang, { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' }).format(new Date(d));

  $effect(() => {
    const slug = page.params.slug;
    data = null;
    error = '';
    (async () => {
      const timeline = await api.timeline(slug);
      const q = { kinds: 'src,tests', bots: 0, ai: 1, algo: 'histogram', series: '' };
      // a part that cannot be had leaves a gap, not an empty page
      const [risk, life, ai, languages, recent, hotspots, sizes, testRatio, simplify, benchmark] = await Promise.all([
        api.risk(timeline.id), api.life(timeline.id), api.ai(timeline.id, { ...q, bucket: 'year' }), api.languages(timeline.id),
        api.contributors(timeline.id, { ...q, ai: 0, period: '90d', sort: 'commits', limit: 10 }), api.hotspots(timeline.id, { ...q, period: '1y', limit: 25 }),
        api.sizes(timeline.id, { bucket: 'quarter', kinds: 'src,tests', count: 'pr', algo: 'histogram' }),
        api.testRatio(timeline.id, { count: 'pr', algo: 'histogram' }),
        api.simplify(timeline.id, { count: 'pr', algo: 'histogram' }),
        api.benchmark(timeline.id)
      ].map((p) => p.catch(() => null)));
      if (page.params.slug === slug) data = { timeline, risk, life, ai, languages, recent, hotspots, sizes, testRatio, simplify, benchmark, now: Date.now() };
    })().catch((e) => { if (page.params.slug === slug) error = e.message; });
  });
  const setLang = (l) => goto(`?lang=${l}`, { replaceState: true, noScroll: true, keepFocus: true });
</script>

<svelte:head><title>{data?.timeline.name ?? 'histoloc'}: {t.report.toLowerCase()}</title></svelte:head>

<div class="bar">
  <a href="/p/{page.params.slug}">← {t.full}</a>
  <div class="seg" role="group" aria-label="language"><button class:on={lang === 'en'} onclick={() => setLang('en')}>English</button><button class:on={lang === 'id'} onclick={() => setLang('id')}>Indonesia</button></div>
  <button class="primary" disabled={!data} onclick={() => window.print()}>{t.print}</button>
</div>

{#if error}
  <p class="card err" role="alert">{error}</p>
{:else if !data}
  <p class="muted">{t.loading}</p>
{:else if !list.length}
  <p class="card">{t.none}</p>
{:else}
  <article class="card sheet" {lang}>
    <header class="top">
      <div class="kind">{t.report}</div>
      <h1>{data.timeline.name}</h1>
      <div class="muted">{data.timeline.description || data.timeline.slug}<br />{t.date} {date(data.now)} · {t.upto} {date(data.timeline.points.at(-1).at)}</div>
    </header>

    <section>
      <h2>{t.short}</h2>
      <p class="lead">{t.counts(count('risk'), count('watch'))}</p>
      {#each list as f (f.id)}
        <div class="finding {f.level}">
          <div class="tag"><span aria-hidden="true">{ICON[f.level]}</span> {t[f.level]}</div>
          <div><h3>{f.title}</h3><p>{f.text}</p>{#if f.ask}<p class="ask"><b>{t.ask}</b> {f.ask}</p>{/if}</div>
        </div>
      {/each}
    </section>

    <section class="keep">
      <h2>{t.grown}</h2>
      <CompareChart timelines={[data.timeline]} {lang} height={260} />
      <p class="muted small">{t.grownNote}</p>
    </section>

    <section class="tech">
      <h2>{t.tech}</h2>
      {#if data.risk?.components.length}
        <h3>{t.parts}</h3>
        <table>
          <thead><tr><th>{t.part}</th><th>{t.main}</th><th class="num">{t.share}</th><th class="num">{t.people}</th><th>{t.lastc}</th></tr></thead>
          <tbody>
            {#each data.risk.components.slice(0, 10) as c}
              <tr><td>{c.component}</td><td>{c.top[0].name}</td><td class="num">{num(Math.round((100 * c.top[0].lines) / c.lines))}%</td><td class="num">{num(c.people)}</td><td class="nowrap">{c.top[0].last ? date(c.top[0].last) : '–'}</td></tr>
            {/each}
          </tbody>
        </table>
        <p class="muted small">{t.partsNote}</p>
      {/if}
      {#if data.hotspots?.length}
        <div class="keep"><h3>{t.hot}</h3>
        <table>
          <thead><tr><th>{t.file}</th><th class="num">{t.changes}</th><th class="num">{t.people}</th></tr></thead>
          <tbody>{#each data.hotspots.filter((h) => handWritten(h.path)).slice(0, 7) as h}<tr><td class="path">{h.path}</td><td class="num">{num(h.commits)}</td><td class="num">{num(h.authors)}</td></tr>{/each}</tbody>
        </table>
        <p class="muted small">{t.hotNote}</p></div>
      {/if}
      {#if data.sizes?.commits || data.testRatio?.buckets?.length || data.simplify?.weeks}
        <div class="keep"><h3>{t.eng}</h3>
        <table>
          <tbody>
            {#if data.sizes?.commits}
              <tr><td>{t.sizeLabel}</td><td class="num">{num(Math.round(data.sizes.median))}</td></tr>
              <tr><td>{t.p90Label}</td><td class="num">{num(Math.round(data.sizes.p90))}</td></tr>
              <tr><td>{t.giantLabel}</td><td class="num">{(100 * data.sizes.giant_share).toFixed(1)}% ({num(data.sizes.giant_count)} / {num(data.sizes.commits)})</td></tr>
            {/if}
            {#if data.testRatio?.ratio != null}
              <tr><td>{t.testNewLabel}</td><td class="num">{(100 * data.testRatio.ratio).toFixed(1)}%</td></tr>
            {/if}
            {#if data.simplify?.weeks}
              <tr><td>{t.simpLabel}</td><td class="num">{num(data.simplify.count)} / {num(data.simplify.weeks)} (−{num(data.simplify.src_reduced)} src)</td></tr>
            {/if}
            {#if data.benchmark?.test_share}
              <tr><td>{t.bench} ({t.testNewLabel.split(' ')[0]})</td><td class="num">{data.benchmark.test_share.percentile}th percentile ({num(data.benchmark.total_projects)} projects)</td></tr>
            {/if}
          </tbody>
        </table></div>
      {/if}
    </section>

    <section class="keep">
      <h2>{t.limits}</h2>
      <ul>{#each t.limitsText as l}<li>{l}</li>{/each}</ul>
      <p class="muted small">{t.rules}</p>
      <p class="muted small">{t.made} histoloc · {location.origin}/report/{page.params.slug}</p>
    </section>
  </article>
{/if}

<style>
  .bar { display: flex; align-items: center; gap: 14px; flex-wrap: wrap; margin: 8px auto 14px; max-width: 820px; }
  .bar a { margin-right: auto; }
  .seg { display: inline-flex; }
  .seg button { border-radius: 0; margin-left: -1px; padding: 5px 11px; font-size: 13px; }
  .seg button:first-child { border-radius: 7px 0 0 7px; }
  .seg button:last-child { border-radius: 0 7px 7px 0; }
  .seg button.on { background: var(--text-primary); color: var(--surface-1); border-color: var(--text-primary); }
  .sheet { max-width: 820px; margin: 0 auto; padding: 40px 48px; box-sizing: border-box; line-height: 1.5; }
  .kind { font-size: 13px; font-weight: 600; color: var(--accent); }
  h1 { font-size: 34px; margin: 2px 0 6px; line-height: 1.15; }
  h2 { font-size: 20px; margin: 34px 0 6px; }
  h3 { font-size: 16px; margin: 0 0 2px; }
  .tech h3 { margin-top: 18px; }
  .lead { margin: 0 0 14px; font-size: 17px; }
  .finding { display: grid; grid-template-columns: 132px 1fr; gap: 6px 18px; padding: 14px 0; border-top: 1px solid var(--border); break-inside: avoid; }
  .finding p { margin: 0; }
  .finding .ask { margin-top: 6px; }
  .tag { font-size: 13px; font-weight: 600; white-space: nowrap; padding-top: 2px; }
  .risk .tag { color: var(--danger); }
  .watch .tag { color: #a65300; }
  .good .tag { color: var(--diff-add); }
  .info .tag { color: var(--text-secondary); }
  .info .tag span { font-style: italic; font-family: Georgia, serif; padding: 0 3px; }
  .small { font-size: 12px; }
  .path { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 12px; word-break: break-all; }
  .err { color: var(--danger); }
  ul { margin: 6px 0; padding-left: 20px; }
  @media (prefers-color-scheme: dark) { .watch .tag { color: #f0a050; } }
  @media (max-width: 640px) { .sheet { padding: 22px 18px; } .finding { grid-template-columns: 1fr; } }
  @media print {
    @page { size: A4; margin: 16mm 15mm; }
    .bar { display: none; }
    .sheet { border: 0; padding: 0; max-width: none; font-size: 11pt; }
    h2 { break-after: avoid; }
    h3 { break-after: avoid; }
    .keep, tr { break-inside: avoid; }
  }
</style>
