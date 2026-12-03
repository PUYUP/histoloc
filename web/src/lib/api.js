async function req(path, opts = {}) {
  const res = await fetch(path, { headers: { 'content-type': 'application/json' }, ...opts });
  const body = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(body.error ?? res.statusText);
  return body;
}

export const api = {
  projects: () => req('/api/projects'),
  resolve: (slug) => req(`/api/resolve?slug=${encodeURIComponent(slug)}`),
  project: (id) => req(`/api/projects/${id}`),
  series: (id, kinds = 'tag,head,daily') => req(`/api/projects/${id}/series?kinds=${kinds}`),
  snapshot: (id) => req(`/api/snapshots/${id}`),
  contributors: (id, q) => req(`/api/projects/${id}/contributors?${new URLSearchParams(q)}`),
  activity: (id, q) => req(`/api/projects/${id}/activity?${new URLSearchParams(q)}`),
  hotspots: (id, q) => req(`/api/projects/${id}/hotspots?${new URLSearchParams(q)}`),
  churn: (id, bucket, kinds, count, algo) => req(`/api/projects/${id}/churn?bucket=${bucket}&kinds=${kinds}&count=${count}&algo=${algo}`),
  submit: (url) => req('/api/projects', { method: 'POST', body: JSON.stringify({ url }) }),
  refresh: (id) => req(`/api/projects/${id}/refresh`, { method: 'POST' }),
  events: (id) => new EventSource(`/api/projects/${id}/events`)
};
