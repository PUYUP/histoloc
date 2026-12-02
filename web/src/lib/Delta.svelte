<script>
  // A signed line count in diff colours: added green, removed red, net by its sign.
  import { plus, minus, signed } from './fmt.js';

  /** kind: 'add' | 'del' | 'net' */
  let { v = 0, kind = 'net' } = $props();

  let text = $derived(kind === 'add' ? plus(v) : kind === 'del' ? minus(v) : signed(v));
  let cls = $derived(!v ? 'zero' : kind === 'add' || (kind === 'net' && v > 0) ? 'add' : 'del');
</script>

<span class={cls}>{text}</span>

<style>
  .add { color: var(--diff-add); }
  .del { color: var(--diff-del); }
  .zero { color: var(--text-secondary); }
</style>
