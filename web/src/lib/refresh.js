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
