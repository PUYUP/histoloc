// node --test src/lib
import assert from 'node:assert/strict';
import test from 'node:test';
import { findings } from './report.js';

const at = (d) => new Date(Date.UTC(2026, 11, 3) - d * 86400000).toISOString();
const comp = (component, lines, top, last = 1) => ({ component, lines, last: at(0), top: [{ name: 'A', lines: top, last: at(last) }] });
const base = () => ({
  now: +new Date(at(0)),
  timeline: { name: 'X', points: [{ at: at(500), code: 1000, src: 900, tests: 100 }, { at: at(1), code: 2000, src: 1400, tests: 600 }] },
  risk: { half: 4, components: [comp('a', 1000, 300), comp('b', 1000, 900, 2)] },
  recent: { commits: 1234, total: 5 },
  life: { series: ['main'], ages: [7, 30, 90, 180, 365, 730], alive: [0.9, 0.8, 0.7, null, null, null], today: 60, written: 100 },
  ai: { commits: 1000, ai_commits: 883, tools: [{ tool: 'amp' }, { tool: 'claude' }, { tool: 'other' }] },
  languages: { today: [{ language: 'TypeScript', lines: 700, year_ago: 300 }, { language: 'JavaScript', lines: 300, year_ago: 700 }] }
});
const get = (d, id, lang) => findings(d, lang).find((f) => f.id === id);

test('dependence on one person', () => {
  const d = base();
  assert.equal(get(d, 'people').level, 'risk'); // exactly half of the code
  assert.match(get(d, 'people').title, /^50% of the code depends on one person/);
  d.risk.components.push(comp('c', 1500, 300));
  assert.equal(get(d, 'people').level, 'watch');
  d.risk.components = [comp('a', 1000, 300)];
  assert.equal(get(d, 'people').level, 'good');
  assert.match(get(d, 'people').text, /None of the 1 parts depends/);
});

test('a main author who left', () => {
  const d = base();
  assert.equal(get(d, 'away'), undefined);
  d.risk.components[1] = comp('b', 1000, 900, 200);
  assert.equal(get(d, 'away').level, 'risk');
  assert.match(get(d, 'away').text, /"b"/);
});

test('activity', () => {
  const d = base();
  assert.match(get(d, 'activity').text, /1,234 changes by 5 people .* 2 December 2026|1,234 changes by 5 people .*December 2, 2026/);
  d.now += 200 * 86400000;
  assert.equal(get(d, 'activity').level, 'watch');
  assert.match(get(d, 'activity').title, /201 days/);
});

test('tests, size, languages, life, AI', () => {
  const d = base();
  assert.match(get(d, 'tests').title, /^30%/);
  assert.match(get(d, 'size').text, /grew by 100% in the last 12 months/);
  assert.match(get(d, 'languages').text, /from JavaScript to TypeScript: a year ago JavaScript had 70%, now 30%/);
  assert.match(get(d, 'life').title, /^30% of new code is replaced within 90 days/);
  assert.match(get(d, 'ai').text, /^Mostly Amp and Claude\./);
  d.timeline.points[1] = { at: at(1), code: 2000, src: 1000, tests: 0 };
  assert.equal(get(d, 'tests').level, 'watch');
  assert.match(get(d, 'size').text, /About 50% of it is copied/);
  d.timeline.points.shift();
  d.ai.ai_commits = 0;
  assert.match(get(d, 'size').text, /It started from 2,000 lines/);
  assert.match(get(d, 'ai').title, /^No change names/);
});

test('order, missing parts and Indonesian', () => {
  const levels = findings(base()).map((f) => f.level);
  assert.deepEqual(levels, [...levels].sort((a, b) => ['risk', 'watch', 'good', 'info'].indexOf(a) - ['risk', 'watch', 'good', 'info'].indexOf(b)));
  assert.deepEqual(findings({ now: 0 }), []);
  assert.ok(findings({ now: base().now, timeline: base().timeline }).length >= 2);
  assert.match(get(base(), 'activity', 'id').text, /^1\.234 perubahan oleh 5 orang .* 2 Desember 2026/);
  for (const lang of ['en', 'id'])
    for (const f of findings(base(), lang)) assert.doesNotMatch(f.title + f.text + (f.ask ?? ''), /undefined|NaN|null|\[object/, `${lang} ${f.id}`);
});
