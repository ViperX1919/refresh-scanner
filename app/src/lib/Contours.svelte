<script lang="ts">
  // Faint contour lines behind the whole window, drawn once.
  const hill = (cx: number, cy: number, rings: number, step: number, lean: number) =>
    Array.from({ length: rings }, (_, i) => {
      const r = (i + 1) * step;
      const points = Array.from({ length: 12 }, (_, k) => {
        const a = (k / 12) * Math.PI * 2;
        const wobble = 1 + 0.16 * Math.sin(a * 3 + lean) + 0.09 * Math.cos(a * 5 + i * 0.5 + lean);
        return [cx + Math.cos(a) * r * wobble * 1.35, cy + Math.sin(a) * r * wobble];
      });
      // A closed curve through the midpoints keeps each line smooth.
      const mid = (p: number) => [0, 1].map((d) => (points[p % 12][d] + points[(p + 1) % 12][d]) / 2);
      return (
        `M${mid(11)}` + points.map((p, k) => `Q${p} ${mid(k)}`).join('') + 'Z'
      );
    });

  const lines = [...hill(1250, 120, 9, 52, 0.4), ...hill(260, 780, 8, 58, 2.1), ...hill(780, 460, 3, 70, 4)];
</script>

<svg viewBox="0 0 1600 900" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
  {#each lines as d (d)}<path {d} />{/each}
</svg>

<style>
  svg { position: fixed; inset: 0; width: 100%; height: 100%; z-index: -1; pointer-events: none; }
  path { fill: none; stroke: var(--contour); stroke-opacity: 0.17; stroke-width: 1.2; vector-effect: non-scaling-stroke; }
</style>
