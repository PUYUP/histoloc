async function req(path, opts = {}) {
  const res = await fetch(path, { headers: { 'content-type': 'application/json' }, ...opts });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw Object.assign(new Error(body.error ?? res.statusText), { login: body.login === true });
  return body;
}

export const api = {
  session: () => req('/api/session'),
  signOut: () => req('/auth/logout', { method: 'POST' }),
  profile: (provider, login) => req(`/api/users/${encodeURIComponent(provider)}/${encodeURIComponent(login)}`),
  removeSubmission: (id) => req(`/api/me/submissions/${id}`, { method: 'DELETE' }),
  deleteMe: () => req('/api/me', { method: 'DELETE' }),
  projects: () => req('/api/projects'),
  highlights: () => req('/api/highlights'),
  resolve: (slug) => req(`/api/resolve?slug=${encodeURIComponent(slug)}`),
  timeline: (slug) => req(`/api/timeline?slug=${encodeURIComponent(slug)}`),
  project: (id) => req(`/api/projects/${id}`),
  series: (id, kinds = 'tag,head,daily') => req(`/api/projects/${id}/series?kinds=${kinds}`),
  snapshot: (id) => req(`/api/snapshots/${id}`),
  contributors: (id, q) => req(`/api/projects/${id}/contributors?${new URLSearchParams(q)}`),
  activity: (id, q) => req(`/api/projects/${id}/activity?${new URLSearchParams(q)}`),
  languages: (id, count = 'own') => req(`/api/projects/${id}/languages?count=${count}`),
  life: (id) => req(`/api/projects/${id}/life`),
  survivors: (id, q) => req(`/api/projects/${id}/survivors?${new URLSearchParams(q)}`),
  risk: (id) => req(`/api/projects/${id}/risk`),
  ai: (id, q) => req(`/api/projects/${id}/ai?${new URLSearchParams(q)}`),
  behind: (id, list, q) => req(`/api/projects/${id}/${list}?${new URLSearchParams(q)}`),
  hotspots: (id, q) => req(`/api/projects/${id}/hotspots?${new URLSearchParams(q)}`),
  churn: (id, bucket, kinds, count, algo) => req(`/api/projects/${id}/churn?bucket=${bucket}&kinds=${kinds}&count=${count}&algo=${algo}`),
  sizes: (id, q) => req(`/api/projects/${id}/sizes?${new URLSearchParams(q)}`),
  testRatio: (id, q) => req(`/api/projects/${id}/test-ratio?${new URLSearchParams(q)}`),
  simplify: (id, q) => req(`/api/projects/${id}/simplify?${new URLSearchParams(q)}`),
  benchmark: (id) => req(`/api/projects/${id}/benchmark`),
  org: (prefix) => req(`/api/org?prefix=${encodeURIComponent(prefix)}`),
  orgs: () => req('/api/orgs'),
  index: () => req('/api/index'),
  globalAI: () => req('/api/ai'),
  submit: (url) => req('/api/projects', { method: 'POST', body: JSON.stringify({ url }) }),
  refresh: (id) => req(`/api/projects/${id}/refresh`, { method: 'POST' }),
  events: (id) => new EventSource(`/api/projects/${id}/events`)
};
