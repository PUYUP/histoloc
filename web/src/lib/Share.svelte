<script>
  /** README badge of a project, ready to copy */
  let { slug, name } = $props();

  const METRICS = [
    ['code', 'Lines of code'],
    ['lines', 'Total lines'],
    ['growth', 'Growth in 30 days'],
    ['tests', 'Test share'],
    ['survival', '90d survival'],
    ['ai', 'Commits crediting AI']
  ];
  let metric = $state('code');
  let copied = $state(false);
  let path = $derived(`/badge/${slug.split('/').map(encodeURIComponent).join('/')}.svg${metric === 'code' ? '' : `?metric=${metric}`}`);
  let page = $derived(`${location.origin}/p/${slug}`);
  let markdown = $derived(`[![${name.replace(/[[\]\\]/g, '')}: ${METRICS.find((m) => m[0] === metric)[1].toLowerCase()}](${location.origin}${path})](${page})`);

  async function copy() {
    try {
      await navigator.clipboard.writeText(markdown);
      copied = true;
      setTimeout(() => (copied = false), 2000);
    } catch {
      document.getElementById('badge-code')?.select(); // no permission: select it for copying by hand
    }
  }
</script>

<div class="share">
  <div class="seg" role="group" aria-label="badge">
    {#each METRICS as [m, l]}<button class:on={metric === m} onclick={() => (metric = m)}>{l}</button>{/each}
  </div>
  <img src={path} alt="Badge preview" height="20" />
  <div class="code">
    <input id="badge-code" readonly value={markdown} aria-label="Markdown of the badge" onfocus={(e) => e.currentTarget.select()} />
    <button onclick={copy}>{copied ? 'Copied' : 'Copy Markdown'}</button>
  </div>
</div>

<style>
  .share { display: flex; flex-direction: column; align-items: flex-start; gap: 12px; }
  .code { display: flex; gap: 8px; width: 100%; }
  input {
    flex: 1; min-width: 0; font: 12.5px ui-monospace, SFMono-Regular, Menlo, monospace; padding: 7px 10px; border-radius: 7px;
    border: 1px solid var(--border); background: var(--surface-0); color: var(--text-primary);
  }
  .seg { display: inline-flex; }
  .seg button { border-radius: 0; margin-left: -1px; padding: 5px 11px; font-size: 13px; }
  .seg button:first-child { border-radius: 7px 0 0 7px; }
  .seg button:last-child { border-radius: 0 7px 7px 0; }
  .seg button.on { background: var(--text-primary); color: var(--surface-1); border-color: var(--text-primary); }
</style>
