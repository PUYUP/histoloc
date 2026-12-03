<script>
  let { user, size = 28 } = $props();
  let broken = $state(false);
</script>

{#if user.avatar_url && !broken}
  <img src={user.avatar_url} alt="" width={size} height={size} referrerpolicy="no-referrer" onerror={() => (broken = true)} />
{:else}
  <span style="width: {size}px; height: {size}px; font-size: {size * 0.45}px" aria-hidden="true">{user.name.slice(0, 1).toUpperCase()}</span>
{/if}

<style>
  img, span { border-radius: 50%; flex: none; }
  img { object-fit: cover; }
  span { display: inline-grid; place-items: center; background: var(--accent); color: #fff; font-weight: 600; }
</style>
