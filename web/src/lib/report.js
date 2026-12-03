/**
 * Turns the statistics of a project into findings a non-technical reader can act on.
 * Pure: everything comes in through `d`, so the rules can be tested (report.test.js).
 *
 * Levels: good | watch | risk for what has a defensible rule, info for what has none. The rules
 * are stated in the report itself.
 */
const DAY = 86400000;
export const RULES = { onePerson: 0.8, riskShare: 0.5, watchShare: 0.2, topRisk: 2 / 3, topWatch: 1 / 3, awayDays: 180, awayShare: 0.02, idleDays: 90, fewTests: 0.1 };

const T = {
  en: {
    locale: 'en',
    size: (v) => [`${v.name} has ${v.code} lines of code`, `${v.grew} Size says how much there is to maintain, not how good it is.${v.foreign}`],
    grew: { year: (p, up) => `It ${up ? 'grew' : 'shrank'} by ${p} in the last 12 months.`, since: (from, d) => `It started from ${from} lines on ${d}.`, flat: () => 'It stayed about the same size in the last 12 months.' },
    foreign: (p) => ` About ${p} of it is copied from others, generated or examples, not written for this project.`,
    people: {
      top: (v) => `${v.top} of the recent code was written by one person`,
      parts: (v) => `${v.share} of the recent code is in parts that only one person knows well`,
      spread: () => 'Knowledge is spread over several people',
      text: (v, level) => `${v.name} wrote the most, ${v.top} of what was added in the last two years of work. ${v.one ? `${v.one} of ${v.all} parts were written at least 80% by a single person` : `No part was written at least 80% by a single person`}, and it takes ${v.half} ${v.half === '1' ? 'person' : 'people'} to make up half of the recent code. ${level === 'good' ? 'Nobody leaving would take most of the knowledge along.' : 'If that knowledge leaves, the others have to work it out from the code.'}`
    },
    peopleAsk: 'Who can take over each part, and when did they last work on it?',
    away: (v) => [`${v.n === 1 ? 'One part has lost its' : `${v.n} parts have lost their`} main author`, `The person who wrote most of ${v.names} has not contributed for at least 180 days. Questions about ${v.n === 1 ? 'it' : 'them'} may have no one to answer.`],
    awayAsk: 'Who answers for these parts today?',
    active: (v) => [`Work is going on`, `${v.commits} changes by ${v.people} ${v.people === '1' ? 'person' : 'people'} in the last 90 days; the latest is from ${v.last}.`],
    idle: (v) => [`No work for ${v.days} days`, `The latest change is from ${v.last}. That can mean finished, or abandoned; the code does not say which.`],
    idleAsk: 'Is the project complete, paused or abandoned? Who installs security updates?',
    tests: (v) => [`${v.share} of the code is automated tests`, `Tests check that a change does not break something else. The share says that they exist, not that they cover what matters.`],
    noTests: (v) => [v.none ? 'No automated tests were recognised' : `Only ${v.share} of the code is automated tests`, `Without tests, every change has to be checked by hand, or is not checked. Tests kept inside source files are not recognised here.`],
    testsAsk: 'Do tests run automatically before a new version goes out, and what do they cover?',
    life: (v) => [`${v.gone} of new code is replaced within ${v.age}`, `Rewriting is normal in a young product and costs work in an old one. Today's code holds ${v.kept} of all lines ever written.`],
    age: { 30: '30 days', 90: '90 days', 180: '6 months', 365: 'a year' },
    ai: (v) => [`${v.share} of changes name an AI tool`, `Mostly ${v.tools}. Only changes that say so can be counted; the real use may be higher. How much the tools wrote is not recorded.`],
    noAi: () => ['No change names an AI tool', 'That does not mean none was used: many tools leave no trace.'],
    aiAsk: 'What are the rules for using AI tools, and who reviews what they write?',
    lang: (v) => [`Written mainly in ${v.main}`, v.n > 1 ? `${v.list}. Whoever takes over needs people who know ${v.n === 2 ? 'both' : 'these'}.` : `Whoever takes over needs people who know it.`],
    langMove: (v) => ` The code is moving from ${v.from} to ${v.to}: a year ago ${v.from} had ${v.a}, now ${v.b}.`,
    and: ' and '
  },
  id: {
    locale: 'id',
    size: (v) => [`${v.name} berisi ${v.code} baris kode`, `${v.grew} Ukuran menunjukkan seberapa banyak yang harus dirawat, bukan seberapa bagus.${v.foreign}`],
    grew: { year: (p, up) => `Dalam 12 bulan terakhir ${up ? 'bertambah' : 'berkurang'} ${p}.`, since: (from, d) => `Awalnya ${from} baris pada ${d}.`, flat: () => 'Ukurannya hampir tidak berubah dalam 12 bulan terakhir.' },
    foreign: (p) => ` Sekitar ${p} di antaranya salinan kode pihak lain, kode yang dibuat otomatis, atau contoh, bukan ditulis khusus untuk proyek ini.`,
    people: {
      top: (v) => `${v.top} kode terbaru ditulis oleh satu orang`,
      parts: (v) => `${v.share} kode terbaru ada di bagian yang hanya dikuasai satu orang`,
      spread: () => 'Pengetahuan tersebar di beberapa orang',
      text: (v, level) => `${v.name} menulis paling banyak, yaitu ${v.top} dari yang ditambahkan dalam dua tahun terakhir pengerjaannya. ${v.one ? `${v.one} dari ${v.all} bagian ditulis paling sedikit 80% oleh satu orang` : 'Tidak ada bagian yang ditulis paling sedikit 80% oleh satu orang'}, dan separuh kode terbaru ditulis oleh ${v.half} orang. ${level === 'good' ? 'Siapa pun yang pergi tidak membawa sebagian besar pengetahuannya.' : 'Kalau pengetahuan itu pergi, yang lain harus mempelajarinya dari kode.'}`
    },
    peopleAsk: 'Siapa yang bisa mengambil alih tiap bagian, dan kapan terakhir kali orang itu mengerjakannya?',
    away: (v) => [`${v.n} bagian kehilangan penulis utamanya`, `Orang yang paling banyak menulis ${v.names} sudah paling sedikit 180 hari tidak berkontribusi. Pertanyaan tentang bagian ini mungkin tidak ada yang bisa menjawab.`],
    awayAsk: 'Siapa yang bertanggung jawab atas bagian ini sekarang?',
    active: (v) => [`Proyek masih dikerjakan`, `${v.commits} perubahan oleh ${v.people} orang dalam 90 hari terakhir. Yang terbaru ${v.last}.`],
    idle: (v) => [`Tidak ada pekerjaan selama ${v.days} hari`, `Perubahan terakhir ${v.last}. Ini bisa berarti sudah selesai, bisa juga ditinggalkan. Kodenya sendiri tidak menjelaskan yang mana.`],
    idleAsk: 'Apakah proyek ini selesai, ditunda, atau ditinggalkan? Siapa yang memasang pembaruan keamanan?',
    tests: (v) => [`${v.share} kode adalah pengujian otomatis`, `Pengujian memeriksa apakah sebuah perubahan merusak bagian lain. Angka ini menunjukkan pengujiannya ada, bukan bahwa yang penting sudah diuji.`],
    noTests: (v) => [v.none ? 'Tidak ditemukan pengujian otomatis' : `Hanya ${v.share} kode yang berupa pengujian otomatis`, `Tanpa pengujian, setiap perubahan harus diperiksa manual, atau tidak diperiksa sama sekali. Pengujian yang ditulis di dalam file kode biasa tidak dikenali di sini.`],
    testsAsk: 'Apakah pengujian berjalan otomatis sebelum versi baru dirilis, dan apa saja yang diuji?',
    life: (v) => [`${v.gone} kode baru sudah diganti dalam ${v.age}`, `Menulis ulang itu wajar di produk muda, dan menjadi biaya di produk lama. Dari semua baris yang pernah ditulis, ${v.kept} masih ada di kode hari ini.`],
    age: { 30: '30 hari', 90: '90 hari', 180: '6 bulan', 365: 'setahun' },
    ai: (v) => [`${v.share} perubahan menyebut alat AI`, `Terutama ${v.tools}. Yang bisa dihitung hanya perubahan yang menyebutkannya, jadi pemakaian sebenarnya mungkin lebih tinggi. Seberapa banyak yang ditulis AI tidak tercatat.`],
    noAi: () => ['Tidak ada perubahan yang menyebut alat AI', 'Bukan berarti AI tidak dipakai, karena banyak alat tidak meninggalkan jejak.'],
    aiAsk: 'Apa aturan pemakaian AI di tim ini, dan siapa yang memeriksa hasilnya?',
    lang: (v) => [`Ditulis terutama dalam ${v.main}`, v.n > 1 ? `${v.list}. Siapa pun yang mengambil alih perlu orang yang menguasai ${v.n === 2 ? 'keduanya' : 'bahasa-bahasa ini'}.` : `Siapa pun yang mengambil alih perlu orang yang menguasainya.`],
    langMove: (v) => ` Kodenya sedang berpindah dari ${v.from} ke ${v.to}: setahun lalu porsi ${v.from} ${v.a}, sekarang ${v.b}.`,
    and: ' dan '
  }
};

const TOOL = { claude: 'Claude', amp: 'Amp', cursor: 'Cursor', copilot: 'GitHub Copilot', codex: 'Codex', gemini: 'Gemini', devin: 'Devin', jules: 'Jules', openhands: 'OpenHands', aider: 'Aider', droid: 'Droid', sweep: 'Sweep' };

/** Languages as people speak of them: dialects together, data formats left out. */
function spoken(list) {
  const SAME = { TSX: 'TypeScript', JSX: 'JavaScript', 'C++ Header': 'C++', 'C Header': list.some((l) => l.language === 'C++') ? 'C++' : 'C', 'C++ Module': 'C++' };
  const DATA = new Set(['JSON', 'YAML', 'TOML', 'XML', 'SVG', 'Markdown', 'MDX', 'INI', 'Plain Text', 'CSV']);
  const m = new Map();
  for (const l of list) {
    if (DATA.has(l.language)) continue;
    const k = SAME[l.language] ?? l.language;
    const o = m.get(k) ?? { language: k, lines: 0, year_ago: 0 };
    m.set(k, { language: k, lines: o.lines + l.lines, year_ago: o.year_ago === null || l.year_ago === null ? null : o.year_ago + l.year_ago });
  }
  return [...m.values()].sort((a, b) => b.lines - a.lines);
}

/** Files that tools rewrite say nothing about where people work. */
export const handWritten = (path) => !/(^|\/)(package-lock\.json|pnpm-lock\.yaml|go\.sum|[^/]+\.(lock|lockb))$/.test(path);

/**
 * d: {timeline, risk, life, ai, languages, recent: contributors of the last 90 days, now}
 * returns [{id, level, title, text, ask?}], the most pressing first
 */
export function findings(d, lang = 'en') {
  const t = T[lang] ?? T.en;
  const num = (n) => new Intl.NumberFormat(t.locale).format(Math.round(n));
  const pct = (v) => {
    const p = 100 * v;
    if (p > 0 && p < 1) return `<${num(1)}%`;
    if (p > 99 && p < 100) return `>${num(99)}%`;
    return `${num(p)}%`;
  };
  const date = (x) => new Intl.DateTimeFormat(t.locale, { day: 'numeric', month: 'long', year: 'numeric', timeZone: 'UTC' }).format(new Date(x));
  const join = (a) => (a.length < 2 ? a.join('') : a.slice(0, -1).join(', ') + (a.length > 2 ? ',' : '') + t.and + a.at(-1));
  const out = [];
  const add = (id, level, [title, text], ask) => out.push({ id, level, title, text, ...(ask && { ask }) });
  const pts = d.timeline?.points ?? [];
  const last = pts.at(-1);
  if (!last) return out;
  const end = +new Date(last.at);

  // people
  const comps = d.risk?.components ?? [];
  if (comps.length) {
    const all = comps.reduce((s, c) => s + c.lines, 0);
    const one = comps.filter((c) => c.top[0].lines / c.lines >= RULES.onePerson);
    const share = one.reduce((s, c) => s + c.lines, 0) / all;
    // the person with the most lines overall. Only the top three per part are known, so this can
    // only be too low, never too high.
    const by = new Map();
    for (const p of comps.flatMap((c) => c.top).filter((p) => p.last)) {
      const k = p.login || p.name;
      by.set(k, { name: p.name, lines: (by.get(k)?.lines ?? 0) + p.lines });
    }
    const first = [...by.values()].sort((a, b) => b.lines - a.lines)[0] ?? { name: '–', lines: 0 };
    const top = first.lines / all;
    const level = top >= RULES.topRisk || share >= RULES.riskShare ? 'risk' : top >= RULES.topWatch || share >= RULES.watchShare || d.risk.half < 3 ? 'watch' : 'good';
    const v = { name: first.name, top: pct(top), share: pct(share), one: one.length && num(one.length), all: num(comps.length), half: num(d.risk.half) };
    // what is worse goes into the title
    const title = level === 'good' ? t.people.spread(v) : top < RULES.topRisk && share > top ? t.people.parts(v) : t.people.top(v);
    add('people', level, [title, t.people.text(v, level)], level === 'good' ? null : t.peopleAsk);
    const newest = Math.max(...comps.map((c) => +new Date(c.last)));
    const away = comps.filter((c) => c.top[0].last && c.top[0].lines / c.lines >= 0.5 && (newest - +new Date(c.top[0].last)) / DAY > RULES.awayDays);
    const awayShare = away.reduce((s, c) => s + c.lines, 0) / all;
    if (awayShare >= RULES.awayShare) add('away', awayShare >= RULES.watchShare ? 'risk' : 'watch', t.away({ n: away.length, names: join(away.slice(0, 3).map((c) => `"${c.component}"`)) }), t.awayAsk);
  }

  // still worked on?
  const idle = Math.floor((d.now - end) / DAY);
  if (idle > RULES.idleDays) add('activity', 'watch', t.idle({ days: num(idle), last: date(end) }), t.idleAsk);
  else if (d.recent?.commits) add('activity', 'good', t.active({ commits: num(d.recent.commits), people: num(d.recent.total), last: date(end) }));

  // tests
  const own = last.src + last.tests;
  if (own) {
    const s = last.tests / own;
    if (s < RULES.fewTests) add('tests', 'watch', t.noTests({ none: !last.tests, share: pct(s) }), t.testsAsk);
    else add('tests', 'good', t.tests({ share: pct(s) }), t.testsAsk);
  }

  // size
  const yearAgo = pts.findLast((p) => +new Date(p.at) <= end - 365 * DAY);
  let grew;
  if (yearAgo?.code) {
    const g = (last.code - yearAgo.code) / yearAgo.code;
    grew = Math.abs(g) < 0.02 ? t.grew.flat() : t.grew.year(pct(Math.abs(g)), g > 0);
  } else grew = t.grew.since(num(pts[0].code), date(pts[0].at));
  const foreign = last.code ? 1 - own / last.code : 0;
  add('size', 'info', t.size({ name: d.timeline.name, code: num(last.code), grew, foreign: foreign >= 0.1 ? t.foreign(pct(foreign)) : '' }));

  // languages
  const langs = spoken(d.languages?.today ?? []);
  if (langs.length) {
    const sum = langs.reduce((s, l) => s + l.lines, 0);
    const main = langs.filter((l) => l.lines / sum >= 0.1).slice(0, 4);
    const top = main.length ? main : langs.slice(0, 1);
    let [title, text] = t.lang({ main: top[0].language, n: top.length, list: join(top.map((l) => `${l.language} ${pct(l.lines / sum)}`)) });
    if (langs.every((l) => l.year_ago !== null)) {
      const before = langs.reduce((s, l) => s + l.year_ago, 0);
      const moved = langs.map((l) => ({ l, a: before ? l.year_ago / before : 0, b: l.lines / sum })).sort((p, q) => q.b - q.a - (p.b - p.a));
      const [up, down] = [moved[0], moved.at(-1)];
      if (before && up.b - up.a >= 0.1 && down.a - down.b >= 0.1) text += t.langMove({ from: down.l.language, to: up.l.language, a: pct(down.a), b: pct(down.b) });
    }
    add('languages', 'info', [title, text]);
  }

  // rewriting: the longest age up to a year anything can be said about
  const life = d.life;
  if (life?.series?.length) {
    const i = life.ages.map((a, k) => ({ a, k })).filter(({ a, k }) => t.age[a] && life.alive[k] !== null).at(-1);
    if (i) add('life', 'info', t.life({ gone: pct(1 - life.alive[i.k]), age: t.age[i.a], kept: pct(life.today / life.written) }));
  }

  // AI
  if (d.ai?.commits) {
    if (d.ai.ai_commits) {
      const tools = d.ai.tools.map((x) => TOOL[x.tool]).filter(Boolean).slice(0, 3);
      add('ai', 'info', t.ai({ share: pct(d.ai.ai_commits / d.ai.commits), tools: join(tools.length ? tools : ['AI']) }), t.aiAsk);
    } else add('ai', 'info', t.noAi(), t.aiAsk);
  }

  const order = { risk: 0, watch: 1, good: 2, info: 3 };
  return out.map((f, i) => ({ f, i })).sort((a, b) => order[a.f.level] - order[b.f.level] || a.i - b.i).map((x) => x.f);
}
