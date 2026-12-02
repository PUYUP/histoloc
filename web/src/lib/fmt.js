const compact = new Intl.NumberFormat('en', { notation: 'compact', maximumFractionDigits: 1 });
const full = new Intl.NumberFormat('en');

export const num = (n) => full.format(n ?? 0);
export const short = (n) => compact.format(n ?? 0);
export const day = (d) => (d ? new Date(d).toISOString().slice(0, 10) : '—');

/** Kinds in a fixed order: color follows the kind, never its rank. */
export const KINDS = ['src', 'tests', 'vendor', 'docs', 'other'];
export const kindOf = (k) => (KINDS.includes(k) ? k : 'other');

export function sumKinds(byKind, metric = 'code', only = null) {
  let t = 0;
  for (const [k, v] of Object.entries(byKind ?? {})) if (!only || only.has(kindOf(k))) t += v[metric];
  return t;
}

/** +1,234 / −1,234 / 0 — signed counts without "+0" or "−0" */
export const plus = (n) => (n ? '+' + full.format(n) : '0');
export const minus = (n) => (n ? '−' + full.format(n) : '0');
export const signed = (n) => (n > 0 ? '+' : n < 0 ? '−' : '') + full.format(Math.abs(n ?? 0));
