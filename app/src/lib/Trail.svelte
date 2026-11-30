<script lang="ts" module>
  export interface Point {
    /** What this pass did. */
    kind: string;
    count: number;
  }
</script>

<script lang="ts">
  import Icon, { type IconName } from './Icon.svelte';

  let { points, count }: { points: Point[]; count: number | null } = $props();

  /** Few enough to pick from: the course is finished. */
  const FINISH = 10;
  /** Passes shown after the start; older ones are folded away. */
  const RECENT = 7;

  const compact = new Intl.NumberFormat('en-US', { notation: 'compact', maximumSignificantDigits: 3 });
  const short = (n: number) => (n < 100_000 ? n.toLocaleString('en-US') : compact.format(n));

  const folded = $derived(Math.max(0, points.length - 1 - RECENT));
  const shown = $derived(points.map((p, i) => ({ ...p, i })).filter((p) => p.i === 0 || p.i > folded));

  const shape = (kind: string): IconName | null =>
    kind === 'increased' || kind === 'decreased' || kind === 'unchanged' || kind === 'changed' ? kind : null;

  let list: HTMLElement;
  // Keep the newest pass in view.
  $effect(() => {
    if (points.length) list.scrollTop = list.scrollHeight;
  });
</script>

<nav class="trail" aria-label="Scan trail">
  <div class="found">
    <span class="count" class:long={count !== null && short(count).length > 5}>
      {count === null ? '–' : short(count)}
    </span>
    <span class="dim" title={count?.toLocaleString('en-US')}>
      {count === null ? 'no scan yet' : count === 1 ? 'address left' : 'addresses left'}
    </span>
  </div>

  <ol bind:this={list}>
    {#each shown as point (point.i)}
      {@const finish = point.i === points.length - 1 && point.count > 0 && point.count <= FINISH}
      <li>
        {#if point.i === 0}
          <svg class="mark" viewBox="0 0 28 28" aria-label="Start"><path d="M14 3 26 24H2z" /></svg>
        {:else}
          <span class="mark ring" class:finish>{point.i}</span>
        {/if}
        <span class="text">
          <strong>{short(point.count)}</strong>
          <span class="dim kind">{#if shape(point.kind)}<Icon name={shape(point.kind)!} size={11} />{/if}{point.kind}</span>
        </span>
      </li>
      {#if point.i === 0 && folded}<li class="fold dim">{folded} earlier</li>{/if}
    {/each}
    {#if !points.length}
      <li class="ahead">
        <svg class="mark" viewBox="0 0 28 28" aria-hidden="true"><path d="M14 3 26 24H2z" /></svg>
        <span class="text dim">First scan</span>
      </li>
      <li class="ahead">
        <span class="mark ring">1</span>
        <span class="text dim">Narrow it down</span>
      </li>
      <li class="ahead">
        <span class="mark ring finish"></span>
        <span class="text dim">Save it</span>
      </li>
    {/if}
  </ol>
</nav>

<style>
  .trail { display: flex; flex-direction: column; min-height: 0; padding: 12px 14px; background: color-mix(in srgb, var(--deep) 88%, transparent); border-right: 1px solid var(--line); }
  .found { display: grid; padding-bottom: 14px; border-bottom: 1px solid var(--line); }
  .count { font-size: 46px; font-weight: 700; line-height: 1.05; letter-spacing: -0.02em; }
  .count.long { font-size: 34px; }
  ol { list-style: none; margin: 0; padding: 14px 0 0; overflow: auto; min-height: 0; }
  li { display: flex; align-items: center; gap: 11px; position: relative; padding-bottom: 22px; }
  /* The course line from each control to the next. */
  li:not(:last-child)::after { content: ''; position: absolute; left: 13px; top: 31px; bottom: 3px; width: 2px; background: var(--course); }
  .mark { flex: none; width: 28px; height: 28px; }
  svg.mark { fill: none; stroke: var(--course); stroke-width: 2.5; stroke-linejoin: round; }
  .ring { display: grid; place-items: center; border-radius: 50%; border: 2.5px solid var(--course); font-weight: 700; font-size: 13px; }
  .finish { box-shadow: 0 0 0 2px var(--deep), 0 0 0 4.5px var(--course); }
  .text { display: grid; min-width: 0; line-height: 1.25; }
  strong { font-size: 18px; }
  .kind { display: flex; align-items: center; gap: 4px; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .fold { padding-left: 39px; padding-bottom: 18px; }
  .ahead { opacity: 0.55; }
  li:not(.fold):last-child { padding-bottom: 6px; }
</style>
