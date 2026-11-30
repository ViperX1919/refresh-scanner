<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type PointerRow } from './api';
  import Icon from './Icon.svelte';
  import { attempt } from './toast.svelte';

  let {
    id,
    alive,
    onadded,
  }: {
    id: number;
    alive: boolean;
    /** The chosen pointers are in the saved list now, under these ids. */
    onadded: (ids: number[]) => Promise<void>;
  } = $props();

  const PAGE = 100;

  let page = $state(0);
  let total = $state(0);
  let rows = $state<PointerRow[]>([]);
  /** Chosen pointers by their text, so a choice survives turning the page. */
  let chosen = $state<Record<string, PointerRow>>({});
  let busy = $state(false);
  let started = false;

  const count = $derived(Object.keys(chosen).length);
  const pages = $derived(Math.max(1, Math.ceil(total / PAGE)));

  async function load() {
    const wanted = page;
    const found = await api.pointerList(id, wanted * PAGE, PAGE);
    if (wanted !== page) return;
    total = found.total;
    rows = found.rows;
    // The recommended one starts ticked, so adding it takes one press.
    if (!started && rows.length) {
      chosen = { [rows[0].text]: rows[0] };
      started = true;
    }
  }

  onMount(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout>;
    // Values stay live.
    async function loop() {
      try {
        await load();
      } catch (error) {
        console.error(error);
      }
      if (!stopped) timer = setTimeout(loop, 600);
    }
    loop();
    return () => {
      stopped = true;
      clearTimeout(timer);
    };
  });

  function toggle(row: PointerRow) {
    if (chosen[row.text]) delete chosen[row.text];
    else chosen[row.text] = row;
  }

  async function turn(delta: number) {
    page = Math.min(pages - 1, Math.max(0, page + delta));
    rows = [];
    await attempt(load);
  }

  async function add() {
    busy = true;
    await attempt(async () => {
      const picked = $state.snapshot(chosen);
      await onadded(await api.pointerAdd(id, Object.values(picked).map((r) => r.location)));
    });
    busy = false;
  }
</script>

<p class="dim">
  Every one of these still reaches the value. Best first: the game's own code, then the fewest jumps and the smallest
  offsets. If in doubt, keep the recommended one.
</p>

<div class="table-wrap">
  <table>
    <thead>
      <tr>
        <th class="tick"></th>
        <th class="jumps" title="How many pointers are followed to get there">Jumps</th>
        <th>Pointer</th>
        <th class="value">Value now</th>
      </tr>
    </thead>
    <tbody>
      {#each rows as row, i (row.text)}
        <tr class:picked={!!chosen[row.text]} onclick={() => toggle(row)}>
          <td class="tick">
            <input type="checkbox" aria-label="Choose {row.text}" checked={!!chosen[row.text]} onclick={(e) => e.stopPropagation()} onchange={() => toggle(row)} />
          </td>
          <td>{row.jumps}</td>
          <td title={row.text}>
            {#if page === 0 && i === 0}<span class="best">Recommended</span>{/if}
            <span class="mono">{row.text}</span>
          </td>
          <td class="mono value" class:changed={!row.agrees} title={row.agrees ? '' : 'Not the value most of the others reach'}>
            {row.value}
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
  {#if !rows.length}<div class="empty">{alive ? 'Loading…' : 'Waiting for the game.'}</div>{/if}
</div>

<div class="foot">
  <button class="primary" disabled={!count || busy} onclick={add}>
    <Icon name="plus" />Add {count > 1 ? `${count} ` : ''}to list
  </button>
  <span class="spacer"></span>
  <span class="dim">{total.toLocaleString()} {total === 1 ? 'pointer' : 'pointers'}</span>
  {#if pages > 1}
    <button disabled={page === 0} onclick={() => turn(-1)} aria-label="Previous page"><Icon name="left" /></button>
    <span class="dim">{page + 1} / {pages.toLocaleString()}</span>
    <button disabled={page >= pages - 1} onclick={() => turn(1)} aria-label="Next page"><Icon name="right" /></button>
  {/if}
</div>

<style>
  p { margin: 0; padding-bottom: 10px; max-width: 75ch; }
  .table-wrap { flex: 1 1 300px; min-height: 160px; }
  .tick { width: 36px; }
  .jumps { width: 62px; }
  .value { width: 120px; }
  tbody tr { cursor: pointer; }
  tbody tr.picked { background: var(--raised); box-shadow: inset 3px 0 0 var(--course); }
  .best { margin-right: 8px; padding: 0 6px; border: 1px solid var(--good); border-radius: 3px; color: var(--good); font-size: 12px; }
  .foot { display: flex; align-items: center; gap: 8px; padding-top: 12px; }
</style>
