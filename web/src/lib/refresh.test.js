import { test } from 'node:test';
import assert from 'node:assert/strict';
import { ago, lastCheck, refreshState } from './refresh.js';

const src = (id, last_checked_at, more = {}) => ({ id, series: `s${id}`, last_checked_at, last_error: null, status: { done: 3 }, ...more });

test('the message after Refresh always reaches an end', () => {
  const before = [src(1, 'a'), src(2, null)];
  assert.equal(refreshState(before, before, 2).done, false);
  assert.match(refreshState(before, [src(1, 'b'), src(2, null)], 2).text, /1 done/);
  assert.deepEqual(refreshState(before, [src(1, 'b'), src(2, 'b')], 2), { done: true, text: 'Checked just now. Lines of code are up to date.' });
  // a source still in its cooldown is not checked again and must not be waited for
  assert.equal(refreshState(before, [src(1, 'a'), src(2, 'b')], 1).done, true);
  const counting = refreshState(before, [src(1, 'b', { status: { done: 3, pending: 2 } }), src(2, 'b')], 2);
  assert.equal(counting.done, false);
  assert.match(counting.text, /counting 2/);
  const failed = refreshState(before, [src(1, 'b', { last_error: 'x' }), src(2, 'b')], 2);
  assert.equal(failed.done, true);
  assert.match(failed.text, /^Could not check s1\./);
});

test('when a project was last checked', () => {
  const now = Date.parse('2026-12-04T12:00:00Z');
  const t = (min) => new Date(now - min * 60_000).toISOString();
  assert.deepEqual([-3, 0, 1, 59, 60, 119, 47 * 60, 48 * 60, 10 * 1440].map((m) => ago(t(m), now)),
    ['just now', 'just now', '1 minute ago', '59 minutes ago', '1 hour ago', '1 hour ago', '47 hours ago', '2 days ago', '10 days ago']);
  assert.deepEqual(lastCheck([src(1, t(5)), src(2, t(90))]), { at: t(90), failed: false });
  assert.equal(lastCheck([src(1, t(5)), src(2, null)]), null);
  assert.equal(lastCheck([]), null);
  assert.equal(lastCheck([src(1, t(5), { last_error: 'x' })]).failed, true);
});
