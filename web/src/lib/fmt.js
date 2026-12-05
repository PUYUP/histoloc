const compact = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });
const full = new Intl.NumberFormat('en');

export const num = (n) => full.format(n ?? 0);
export const short = (n) => compact.format(n ?? 0);
export const day = (d) => (d ? new Date(d).toISOString().slice(0, 10) : '—');

/** Kinds in a fixed order: color follows the kind, never its rank. */
export const KINDS = ['src', 'tests', 'vendor', 'docs', 'other'];
export const kindOf = (k) => (KINDS.includes(k) ? k : 'other');

/** One metric of a {code, comment, blank, text, files} row; "lines" is every line of the file, as git counts it
 * for projects on line rules 2. Text: lines of files that are no program (documentation, data). */
export const metricOf = (v, metric) => (metric === 'lines' ? v.code + v.comment + v.blank + (v.text ?? 0) : v[metric] ?? 0);

/** Docs are prose, which tokei counts as comments: in the code view they are measured in all lines. */
export const docsAsLines = (kind, metric) => kind === 'docs' && metric === 'code';
export const kindMetric = (kind, metric) => (docsAsLines(kind, metric) ? 'lines' : metric);

export function sumKinds(byKind, metric = 'code', only = null) {
  let t = 0;
  for (const [k, v] of Object.entries(byKind ?? {})) if (!only || only.has(kindOf(k))) t += metricOf(v, metric);
  return t;
}

/** by_kind of several snapshots added up, e.g. HEAD of framework and skeleton */
export function addKinds(points) {
  const out = {};
  for (const p of points)
    for (const [k, v] of Object.entries(p.by_kind)) {
      const t = (out[k] ??= { files: 0, code: 0, comment: 0, blank: 0, text: 0 });
      for (const m of Object.keys(t)) t[m] += v[m] ?? 0;
    }
  return out;
}

/** +1,234 / −1,234 / 0 — signed counts without "+0" or "−0" */
export const plus = (n) => (n ? '+' + full.format(n) : '0');
export const minus = (n) => (n ? '−' + full.format(n) : '0');
export const signed = (n) => (n > 0 ? '+' : n < 0 ? '−' : '') + full.format(Math.abs(n ?? 0));
