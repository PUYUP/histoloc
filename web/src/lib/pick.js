/** Bar charts with clickable bars: which bar a key leads to; undefined = not a key for moving. */
export function barForKey(key, current, n) {
  const to = { ArrowLeft: (current ?? n) - 1, ArrowRight: (current ?? -1) + 1, Home: 0, End: n - 1 }[key];
  return to === undefined ? undefined : Math.max(0, Math.min(n - 1, to));
}
