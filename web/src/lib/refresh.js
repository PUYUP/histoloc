// What to tell someone who pressed Refresh, from the project before and after.
// `queued` = how many sources the server is going to check.
export function refreshState(before, now, queued) {
  const old = new Map((before ?? []).map((s) => [s.id, s.last_checked_at]));
  const checked = (now ?? []).filter((s) => s.last_checked_at && s.last_checked_at !== old.get(s.id));
  if (checked.length < queued)
    return { done: false, text: `Checking ${queued} source(s) for new commits and tags…${checked.length ? ` ${checked.length} done` : ''}` };
  const failed = checked.filter((s) => s.last_error);
  if (failed.length)
    return { done: true, text: `Could not check ${failed.map((s) => s.series).join(', ')}. The numbers shown are from the last successful check.` };
  const pending = checked.reduce((n, s) => n + (s.status?.pending ?? 0), 0);
  if (pending) return { done: false, text: `Found something new: counting ${pending} version(s)…` };
  return { done: true, text: 'Checked just now. Lines of code are up to date.' };
}

/** "just now", "5 minutes ago", "3 hours ago", "2 days ago" */
export function ago(t, now = Date.now()) {
  const min = Math.floor((now - +new Date(t)) / 60_000);
  if (min < 1) return 'just now'; // also when the visitor's clock is behind
  const [n, unit] = min < 60 ? [min, 'minute'] : min < 48 * 60 ? [Math.floor(min / 60), 'hour'] : [Math.floor(min / 1440), 'day'];
  return `${n} ${unit}${n === 1 ? '' : 's'} ago`;
}

/** When the whole project was last checked: the repository checked longest ago decides. null = not yet. */
export function lastCheck(sources) {
  if (!sources?.length || sources.some((s) => !s.last_checked_at)) return null;
  const at = sources.map((s) => s.last_checked_at).sort((a, b) => +new Date(a) - +new Date(b))[0];
  return { at, failed: sources.some((s) => s.last_error) };
}
