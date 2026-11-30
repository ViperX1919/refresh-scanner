<script lang="ts" generics="C extends string">
  import type { Order } from './api';
  import Icon from './Icon.svelte';

  let {
    label,
    column,
    order,
    width,
    class: className = '',
    onsort,
  }: {
    label: string;
    column: C;
    order: Order<C> | null;
    width?: string;
    class?: string;
    onsort: (column: C) => void;
  } = $props();

  const mine = $derived(order?.by === column ? order : null);
</script>

<th class={className} style:width aria-sort={mine ? (mine.descending ? 'descending' : 'ascending') : 'none'}>
  <button type="button" title="Sort by {label.toLowerCase()}" onclick={() => onsort(column)}>
    {label}{#if mine}<span class="arrow"><Icon name={mine.descending ? 'decreased' : 'increased'} size={9} filled /></span>{/if}
  </button>
</th>

<style>
  button {
    display: block;
    border-radius: 0;
    width: 100%;
    padding: 0;
    background: none;
    border: 0;
    color: inherit;
    font: inherit;
    text-align: left;
    overflow: hidden;
  }
  button:hover:not(:disabled) { color: var(--text); background: transparent; }
  .arrow { display: inline-block; margin-left: 6px; color: var(--course); }
</style>
