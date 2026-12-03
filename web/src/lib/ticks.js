const DAY = 86400000;

/** y axis from 0 with at most five round steps */
export function niceScale(max) {
  const step = 10 ** Math.floor(Math.log10(max / 4));
  const m = [1, 2, 2.5, 5, 10].find((f) => max / (step * f) <= 5) * step;
  return { top: Math.ceil(max / m) * m, step: m };
}

/** calendar ticks: the finest unit that still leaves ~80px per label */
export function dateTicks(t0, t1, width, lang = 'en') {
  const MON = Array.from({ length: 12 }, (_, m) => new Intl.DateTimeFormat(lang, { month: 'short', timeZone: 'UTC' }).format(Date.UTC(2020, m, 1)));
  if (!isFinite(t0) || t1 <= t0) return [];
  const room = Math.max(2, Math.floor(width / 80));
  const year = (d) => `${d.getUTCFullYear()}`;
  const units = [
    { months: 0, label: (d) => `${d.getUTCDate()} ${MON[d.getUTCMonth()]}` }, // weeks
    { months: 1, label: (d) => (d.getUTCMonth() === 0 ? `${MON[0]} ${d.getUTCFullYear()}` : MON[d.getUTCMonth()]) },
    { months: 3, label: (d) => `${MON[d.getUTCMonth()]} ${d.getUTCFullYear()}` },
    { months: 12, label: year },
    { months: 24, label: year },
    { months: 60, label: year }
  ];
  for (const u of units) {
    const ticks = [];
    const a = new Date(t0);
    if (u.months === 0) {
      // weeks start on Sunday
      let t = Date.UTC(a.getUTCFullYear(), a.getUTCMonth(), a.getUTCDate());
      t += (7 - new Date(t).getUTCDay()) * DAY;
      for (; t <= t1; t += 7 * DAY) ticks.push(t);
    } else {
      let y = a.getUTCFullYear(), m = Math.ceil((a.getUTCMonth() + 1) / u.months) * u.months;
      if (u.months >= 12) { y = Math.ceil((y + 1) / (u.months / 12)) * (u.months / 12); m = 0; }
      for (let t = Date.UTC(y, m, 1); t <= t1; t = Date.UTC(new Date(t).getUTCFullYear(), new Date(t).getUTCMonth() + u.months, 1))
        if (t >= t0) ticks.push(t);
    }
    if (ticks.length <= room) return ticks.map((t) => ({ t, label: u.label(new Date(t)) }));
  }
  return [];
}

/** ticks for "days since the start" (milliseconds) */
export function ageTicks(span, width) {
  if (!(span > 0)) return [];
  const room = Math.max(2, Math.floor(width / 80));
  const days = span / DAY;
  for (const [step, name] of [[7, 'day'], [14, 'day'], [30, 'day'], [91.3125, 'month'], [182.625, 'month'], [365.25, 'year'], [730.5, 'year'], [1826.25, 'year']]) {
    if (days / step > room) continue;
    const out = [];
    for (let d = step; d <= days; d += step) {
      const n = name === 'day' ? d : name === 'month' ? Math.round(d / 30.4375) : Math.round(d / 365.25);
      out.push({ t: d * DAY, label: name === 'day' ? `day ${n}` : `${n} ${name}${n > 1 ? 's' : ''}` });
    }
    return out;
  }
  return [];
}
