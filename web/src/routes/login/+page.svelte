<script>
  import { page } from '$app/state';
  import { session, PROVIDER, signInURL } from '$lib/session.svelte.js';

  const ERRORS = {
    denied: 'Sign-in was cancelled.',
    expired: 'This sign-in took too long or was opened in another browser. Please try again.',
    failed: 'The sign-in could not be completed. Please try again.',
    unavailable: 'This way to sign in is not available here.',
    limit: 'Too many attempts from your network. Please try again later.',
    other_user: 'That account already belongs to another histoloc user. Sign in with it, or delete that user first.',
    second_account: 'You have already connected an account of this provider.'
  };
  let error = $derived(page.url.searchParams.get('error'));
  let next = $derived(page.url.searchParams.get('next') ?? '/');
</script>

<svelte:head><title>Sign in · histoloc</title></svelte:head>

<section class="card">
  <h1>Sign in</h1>
  {#if error}<p class="err" role="alert">{ERRORS[error] ?? ERRORS.failed}</p>{/if}
  {#if session.loaded && session.user && !error}
    <p>You are signed in as <b>{session.user.name}</b>.</p>
  {:else if session.loaded && !session.providers.length}
    <p class="muted">Signing in is not set up on this server.</p>
  {:else}
    <p class="muted">Add repositories and keep a list of them. Everything can be read without an account.</p>
    {#each session.providers as p}
      <a class="provider" href={signInURL(p, next)} data-sveltekit-reload>Continue with {PROVIDER[p]}</a>
    {/each}
    <p class="muted small">
      histoloc reads your public profile only (name, username and picture). It gets no access to your repositories and stores neither
      your email address nor an access token. The repositories you add are listed on your public profile.
    </p>
  {/if}
</section>

<style>
  section { max-width: 420px; margin: 40px auto; }
  h1 { margin: 0 0 8px; font-size: 24px; }
  .provider {
    display: block; text-align: center; padding: 10px 14px; margin-top: 10px; border-radius: 7px;
    border: 1px solid var(--border); color: var(--text-primary); font-weight: 600;
  }
  .provider:hover { border-color: var(--accent); text-decoration: none; }
  .small { font-size: 12px; margin: 18px 0 0; }
  .err { color: var(--danger); }
</style>
