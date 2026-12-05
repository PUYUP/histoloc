<script>
  import { goto } from '$app/navigation';
  import { page } from '$app/state';
  import { api } from '$lib/api.js';
  import { num, day } from '$lib/fmt.js';
  import Avatar from '$lib/Avatar.svelte';
  import { session, PROVIDER, accountURL, loadSession, signInURL } from '$lib/session.svelte.js';

  let profile = $state(null);
  let error = $state('');

  $effect(() => {
    const { provider, login } = page.params;
    profile = null;
    error = '';
    api.profile(provider, login)
      .then((p) => {
        if (page.params.provider === provider && page.params.login === login) profile = p;
      })
      .catch((e) => (error = e.message === 'not found' ? 'There is no such user.' : e.message));
  });

  let connectable = $derived(
    profile?.me ? session.providers.filter((p) => !profile.user.identities.some((i) => i.provider === p)) : []
  );

  async function act(f) {
    error = '';
    try {
      await f();
    } catch (e) {
      error = e.message;
    }
  }
  const remove = (p) =>
    act(async () => {
      await api.removeSubmission(p.id);
      profile.projects = profile.projects.filter((x) => x.id !== p.id);
    });
  const signOut = () =>
    act(async () => {
      await api.signOut();
      await loadSession();
      goto('/');
    });
  const deleteAccount = () =>
    act(async () => {
      if (!confirm('Delete your histoloc account and your list? The statistics of the repositories stay available.')) return;
      await api.deleteMe();
      await loadSession();
      goto('/');
    });
</script>

<svelte:head><title>{profile?.user.name ?? page.params.login} · histoloc</title></svelte:head>

{#if error}<p class="card err" role="alert">{error}</p>{/if}
{#if profile}
  <div class="head">
    <Avatar user={profile.user} size={64} />
    <div class="who">
      <h1>{profile.user.name}</h1>
      <div class="muted">
        {#each profile.user.identities as i, n}{#if n}{' · '}{/if}<a href={accountURL(i)} target="_blank" rel="noopener noreferrer">{PROVIDER[i.provider]}: {i.login}</a>{/each}
        · here since {day(profile.user.created_at)}
      </div>
    </div>
    {#if profile.me}<button onclick={signOut}>Sign out</button>{/if}
  </div>

  <h2>Repositories</h2>
  <div class="card scroll">
    <table>
      <thead>
        <tr><th>Repository</th><th class="num">Code (latest)</th><th class="num">Total lines</th><th class="num">Files</th><th class="num">Snapshots</th><th>Added</th>{#if profile.me}<th></th>{/if}</tr>
      </thead>
      <tbody>
        {#each profile.projects as p (p.id)}
          <tr>
            <td><a href="/p/{p.slug}">{p.slug}</a></td>
            <td class="num">{num(p.latest.code)}</td>
            <td class="num">{num(p.latest.code + p.latest.comment + p.latest.blank + (p.latest.text ?? 0))}</td>
            <td class="num">{num(p.latest.files)}</td>
            <td class="num">{num(p.done)} / {num(p.snapshots)}</td>
            <td class="nowrap">{day(p.submitted_at)}</td>
            {#if profile.me}<td class="num"><button class="link" onclick={() => remove(p)} aria-label="Remove {p.slug} from my list">Remove</button></td>{/if}
          </tr>
        {:else}
          <tr><td colspan="7" class="muted">{profile.me ? 'Nothing yet. Add a repository on the front page.' : 'No repositories yet.'}</td></tr>
        {/each}
      </tbody>
    </table>
  </div>

  {#if profile.me}
    <h2>Account</h2>
    <div class="card account">
      {#each connectable as p}
        <a href={signInURL(p, page.url.pathname, true)} data-sveltekit-reload>Connect {PROVIDER[p]}</a>
      {/each}
      <button class="danger" onclick={deleteAccount}>Delete account</button>
      <span class="muted small">This page is public. Removing a repository takes it off your list; its statistics stay available.</span>
    </div>
  {/if}
{:else if !error}
  <p class="muted">Loading…</p>
{/if}

<style>
  .head { display: flex; align-items: center; gap: 16px; margin: 12px 0; flex-wrap: wrap; }
  .who { flex: 1; min-width: 200px; }
  h1 { margin: 0; font-size: 26px; }
  h2 { font-size: 16px; margin: 28px 0 10px; }
  .scroll { overflow-x: auto; }
  .account { display: flex; align-items: center; gap: 16px; flex-wrap: wrap; }
  .link { border: 0; background: none; padding: 0; color: var(--accent); }
  .danger { color: var(--danger); }
  .err { color: var(--danger); }
  .small { font-size: 12px; }
</style>
