<script lang="ts" module>
  // One stroke family, 16px grid. Increased, decreased and unchanged keep the
  // same shapes everywhere.
  const PATHS = {
    play: 'M5 3.5v9l7.5-4.5z',
    stop: 'M4.5 4.5h7v7h-7z',
    close: 'M4 4l8 8M12 4l-8 8',
    left: 'M10 3.5 5.5 8l4.5 4.5',
    right: 'M6 3.5 10.5 8 6 12.5',
    down: 'M8 2.5v10M3.5 8.5 8 13l4.5-4.5',
    plus: 'M8 3v10M3 8h10',
    // A paper plane.
    fly: 'M14.5 1.5 1.5 7l5 2.5 2.5 5zM6.5 9.5l8-8',
    increased: 'M8 3.5 14 12.5H2z',
    decreased: 'M8 12.5 2 3.5h12z',
    unchanged: 'M3 6h10M3 10h10',
    changed: 'M3 5.5h9M9.5 3l3 2.5-3 2.5M13 10.5H4M6.5 8l-3 2.5 3 2.5',
    keys: 'M1.5 4h13v8h-13zM4 6.8h.2M7 6.8h.2M10 6.8h.2M5 9.5h6',
    frozen: 'M8 1.5v13M2.4 4.75l11.2 6.5M2.4 11.25l11.2-6.5',
    // A chain of two controls: one address leading to another.
    pointer: 'M1.8 11.5a2.7 2.7 0 1 0 5.4 0a2.7 2.7 0 1 0-5.4 0M8.8 4.5a2.7 2.7 0 1 0 5.4 0a2.7 2.7 0 1 0-5.4 0M6.5 9.6l3-3.2',
  };
  export type IconName = keyof typeof PATHS;
</script>

<script lang="ts">
  let { name, size = 14, filled = false }: { name: IconName; size?: number; filled?: boolean } = $props();
</script>

<svg viewBox="0 0 16 16" width={size} height={size} aria-hidden="true" class:filled>
  <path d={PATHS[name]} />
</svg>

<style>
  svg { flex: none; fill: none; stroke: currentColor; stroke-width: 1.7; stroke-linecap: round; stroke-linejoin: round; }
  svg.filled { fill: currentColor; }
</style>
