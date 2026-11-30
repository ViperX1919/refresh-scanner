<script lang="ts" module>
  export interface MenuItem {
    label: string;
    /** Shown on the right, e.g. "Ctrl+C". */
    hint?: string;
    action: () => unknown;
  }

  export interface Menu {
    x: number;
    y: number;
    items: MenuItem[];
  }
</script>

<script lang="ts">
  let { menu, onclose }: { menu: Menu; onclose: () => void } = $props();

  let box: HTMLElement;
  let width = $state(0);
  let height = $state(0);

  // Keep the whole menu inside the window.
  const left = $derived(Math.max(4, Math.min(menu.x, window.innerWidth - width - 4)));
  const top = $derived(Math.max(4, Math.min(menu.y, window.innerHeight - height - 4)));

  function outside(event: Event) {
    if (!box.contains(event.target as Node)) onclose();
  }
</script>

<svelte:window
  onpointerdowncapture={outside}
  oncontextmenucapture={outside}
  onwheel={onclose}
  onblur={onclose}
  onresize={onclose}
  onkeydown={(e) => e.key === 'Escape' && onclose()}
/>

<div
  class="menu"
  role="menu"
  tabindex="-1"
  style:left="{left}px"
  style:top="{top}px"
  bind:this={box}
  bind:offsetWidth={width}
  bind:offsetHeight={height}
>
  {#each menu.items as item, i (i)}
    <button
      type="button"
      role="menuitem"
      onclick={() => {
        onclose();
        item.action();
      }}
    >
      {item.label}
      {#if item.hint}<span>{item.hint}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 15;
    min-width: 170px;
    padding: 4px;
    display: grid;
    background: var(--deep);
    border: 1px solid var(--line-strong);
    border-radius: 4px;
    box-shadow: 0 8px 24px #0009;
  }
  button { display: flex; justify-content: space-between; gap: 20px; border: 0; background: none; text-align: left; }
  button:hover:not(:disabled) { background: var(--raised); border-color: transparent; }
  span { color: var(--dim); }
</style>
