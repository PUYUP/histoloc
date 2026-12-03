<script>
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { session } from '$lib/session.svelte.js';
  import { api } from '$lib/api.js';
  import { metricOf, num, day } from '$lib/fmt.js';

  let projects = $state([]);
  let error = $state('');
  let url = $state(page.url.searchParams.get('url') ?? ''); // filled in again after signing in
  let busy = $state(false);

  $effect(() => {
    api.projects().then((p) => (projects = p)).catch((e) => (error = e.message));
  });

  async function submit(e) {
    e.preventDefault();
    busy = true;
    error = '';
    try {
      const r = await api.submit(url);
      goto(`/p/${r.slug}`);
    } catch (err) {
      if (err.login) return goto(`/login?next=${encodeURIComponent('/?url=' + encodeURIComponent(url))}`);
      error = err.message;
    } finally {
      busy = false;
    }
  }
</script>

<svelte:head><title>histoloc</title></svelte:head>

<section class="card submit">
  <h1>How big was it, and when?</h1>
  <p class="muted">Lines of code for every release and every day of a repository's history. Paste any public repository.</p>
  <form onsubmit={submit}>
    <input bind:value={url} placeholder="https://github.com/owner/repo" required aria-label="Repository URL" />
    <button class="primary" disabled={busy}>{busy ? 'Checking…' : 'Count it'}</button>
  </form>
  {#if error}<p class="err">{error}</p>{/if}
  {#if session.submit_needs_login && !session.user}<p class="muted small hint">Adding a new repository needs a free sign-in. Reading does not.</p>{/if}
</section>

<h2>Projects</h2>
<div class="card">
  <table>
    <thead>
      <tr><th>Project</th><th class="num" title="Without comments and blank lines">Code (latest)</th><th class="num" title="Code + comments + blank lines">Total lines</th><th class="num">Comments</th><th class="num">Files</th><th>As of</th><th class="num">Snapshots</th></tr>
    </thead>
    <tbody>
      {#each projects as p}
        <tr>
          <td><a href="/p/{p.slug}">{p.name}</a><div class="muted small">{p.description}</div></td>
          <td class="num">{num(p.latest.code)}</td>
          <td class="num">{num(metricOf(p.latest, 'lines'))}</td>
          <td class="num">{num(p.latest.comment)}</td>
          <td class="num">{num(p.latest.files)}</td>
          <td>{day(p.latest_at)}</td>
          <td class="num">{num(p.done)} / {num(p.snapshots)}</td>
        </tr>
      {:else}
        <tr><td colspan="7" class="muted">No projects yet.</td></tr>
      {/each}
    </tbody>
  </table>
</div>

<style>
  h1 { margin: 0 0 4px; font-size: 24px; }
  h2 { font-size: 16px; margin: 28px 0 10px; }
  .submit p { margin: 0 0 14px; }
  form { display: flex; gap: 8px; }
  input {
    flex: 1; font: inherit; padding: 8px 12px; border-radius: 7px;
    border: 1px solid var(--border); background: var(--surface-0); color: var(--text-primary);
  }
  .err { color: var(--danger); margin: 10px 0 0; }
  .hint { margin: 10px 0 0; }
  .small { font-size: 12px; }
</style>
