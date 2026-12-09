<script>
  import { page } from '$app/state';
  import Avatar from '$lib/Avatar.svelte';
  import { session, loadSession, profilePath } from '$lib/session.svelte.js';

  let { children } = $props();
  loadSession();
  // come back to the page where "Sign in" was clicked
  let here = $derived(page.url.pathname === '/login' ? '/' : page.url.pathname + page.url.search);
</script>

<header>
  <a href="/" class="brand">histoloc</a>
  <span class="tag">Historical Line of Code</span>
  <nav>
    <a href="/index">Index</a>
    <a href="/ai">AI</a>
    <a href="/org">Portfolios</a>
    <a href="/compare">Compare</a>
    {#if session.user}
      <a class="me" href={profilePath(session.user)}><Avatar user={session.user} size={24} />{session.user.name}</a>
    {:else if session.providers.length}
      <a href="/login?next={encodeURIComponent(here)}">Sign in</a>
    {/if}
  </nav>
</header>
<main>{@render children()}</main>
<footer>
  <p>
    <strong>histoloc</strong> counts every line of a repository's history once: as code, comment, blank or text.
    Lines of code means code only, read by each language's own reader.
  </p>
  <nav aria-label="Site">
    <a href="/">Projects</a>
    <a href="/index">Weekly LOC Index</a>
    <a href="/ai">AI tools</a>
    <a href="/org">Portfolios</a>
    <a href="/compare">Compare</a>
    <a href="/llms.txt">llms.txt</a>
    <a href="/sitemap.xml">Sitemap</a>
  </nav>
</footer>

<style>
  :global(:root) {
    color-scheme: light;
    --surface-0: #f7f7f5;
    --surface-1: #ffffff;
    --border: #e4e4e0;
    --grid: #ececea;
    --text-primary: #191919;
    --text-secondary: #666666;
    --accent: #257de0;
    --danger: #c62828;
    --series-1: #257de0;
    --series-2: #f47230;
    --series-3: #00b894;
    --series-4: #f2a600;
    --series-5: #ee7fac;
    --diff-add: #1a7f37;  /* GitHub diff green, 5.1:1 on white */
    --diff-del: #cf222e;  /* GitHub diff red, 5.4:1 on white */
    font-family: ui-sans-serif, system-ui, -apple-system, 'Segoe UI', sans-serif;
    background: var(--surface-0);
    color: var(--text-primary);
  }
  @media (prefers-color-scheme: dark) {
    :global(:root) {
      color-scheme: dark;
      --surface-0: #111111;
      --surface-1: #191919;
      --border: #2e2e2e;
      --grid: #262626;
      --text-primary: #efefef;
      --text-secondary: #9c9c9c;
      --accent: #338ced;
      --danger: #ef5350;
      --series-1: #338ced;
      --series-2: #e76624;
      --series-3: #00a888;
      --series-4: #d28e05;
      --series-5: #e24d8b;
      --diff-add: #3fb950;
      --diff-del: #f85149;
    }
  }
  :global(body) { margin: 0; }
  :global(a) { color: var(--accent); text-decoration: none; }
  :global(a:hover) { text-decoration: underline; }
  :global(.card) {
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 16px 20px;
  }
  :global(.muted) { color: var(--text-secondary); }
  :global(.num) { font-variant-numeric: tabular-nums; text-align: right; white-space: nowrap; }
  :global(.wide) { overflow-x: auto; min-width: 0; } /* a table wider than a phone scrolls by itself */
  :global(.nowrap) { white-space: nowrap; }
  :global(table) { border-collapse: collapse; width: 100%; font-size: 14px; }
  :global(th), :global(td) { padding: 6px 10px; border-bottom: 1px solid var(--border); text-align: left; }
  :global(th) { font-weight: 600; color: var(--text-secondary); font-size: 12px; text-transform: uppercase; letter-spacing: .04em; }
  :global(button) {
    font: inherit; padding: 7px 14px; border-radius: 7px; border: 1px solid var(--border);
    background: var(--surface-1); color: var(--text-primary); cursor: pointer;
  }
  :global(button.primary) { background: var(--accent); border-color: var(--accent); color: #fff; }
  :global(button:disabled) { opacity: .5; cursor: default; }
  header {
    display: flex; align-items: baseline; gap: 12px;
    max-width: 1100px; margin: 0 auto; padding: 20px 24px 8px;
  }
  .brand { font-weight: 700; font-size: 20px; color: var(--text-primary); }
  nav { display: flex; align-items: center; gap: 18px; margin-left: auto; align-self: center; font-size: 14px; }
  .me { display: inline-flex; align-items: center; gap: 8px; color: var(--text-primary); }
  .tag { color: var(--text-secondary); font-size: 14px; }
  nav { white-space: nowrap; }
  @media (max-width: 560px) { .tag { display: none; } }
  @media print {
    header, footer { display: none; }
    main { padding: 0; max-width: none; }
    :global(:root) {
      color-scheme: light; background: #fff;
      --surface-0: #fff; --surface-1: #fff; --border: #d8d8d4; --grid: #e6e6e4; --text-primary: #191919; --text-secondary: #555;
      --accent: #1b64be; --danger: #b71c1c; --series-1: #257de0; --series-2: #f47230; --series-3: #00b894; --diff-add: #1a7f37;
    }
    :global(body) { print-color-adjust: exact; -webkit-print-color-adjust: exact; }
  }
  main { max-width: 1100px; margin: 0 auto; padding: 8px 24px 48px; }
  footer {
    max-width: 1100px; margin: 0 auto; padding: 16px 24px 40px;
    border-top: 1px solid var(--border); color: var(--text-secondary); font-size: 13px;
  }
  footer p { margin: 0 0 8px; }
  footer nav { margin: 0; justify-content: flex-start; flex-wrap: wrap; gap: 6px 16px; white-space: normal; }
</style>
