<script lang="ts">
  import { api, DRAG_RESULTS, isNumber, typeLabel, VALUE_TYPES, type ListRow, type ValueType } from './api';
  import { unlikely } from './outliers';
  import { attempt } from './toast.svelte';
  import Unlikely from './Unlikely.svelte';

  let { entries, attached, onchanged }: { entries: ListRow[]; attached: boolean; onchanged: () => Promise<void> } =
    $props();

  type Field = 'name' | 'group' | 'value';
  let editing = $state<{ id: number; field: Field } | null>(null);
  let draft = $state('');
  let original = '';

  let adding = $state(false);
  let newAddress = $state('');
  let newName = $state('');
  let newType = $state<ValueType>('i32');
  let newLength = $state(16);

  let selected = $state<number[]>([]);
  let anchor = 0;
  let dropping = $state(false);
  let wrap: HTMLElement;

  // Entries can disappear (removed, or another game attached).
  const chosen = $derived(selected.filter((id) => entries.some((e) => e.id === id)));

  /** An action on a selected row applies to the whole selection. */
  const targets = (row: ListRow) => (chosen.includes(row.id) ? chosen : [row.id]);

  /** Values far from the others of the same type and group. */
  const flagged = $derived.by(() => {
    const sets: Record<string, ListRow[]> = {};
    for (const e of entries) {
      if (isNumber(e.valueType)) (sets[`${e.valueType}|${e.group}`] ??= []).push(e);
    }
    return Object.values(sets).flatMap((rows) => {
      const bad = unlikely(rows.map((r) => r.value));
      return rows.filter((_, i) => bad[i]).map((r) => r.id);
    });
  });

  function select(event: MouseEvent, index: number) {
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLButtonElement) return;
    wrap.focus({ preventScroll: true });
    const id = entries[index].id;
    if (event.shiftKey) {
      const [a, b] = [Math.min(anchor, index), Math.max(anchor, index)];
      selected = entries.slice(a, b + 1).map((e) => e.id);
      return;
    }
    anchor = index;
    if (event.ctrlKey) {
      selected = chosen.includes(id) ? chosen.filter((s) => s !== id) : [...chosen, id];
    } else if (!chosen.includes(id)) {
      // Clicking inside a selection keeps it, so a value can be double-clicked.
      selected = [id];
    }
  }

  const remove = (ids: number[]) => run(() => api.listRemove(ids));

  function listKeys(event: KeyboardEvent) {
    if (event.target instanceof HTMLInputElement) return;
    if (event.ctrlKey && event.key.toLowerCase() === 'a') {
      event.preventDefault();
      selected = entries.map((e) => e.id);
    } else if (event.key === 'Escape') {
      selected = [];
    } else if (event.key === 'Delete' && chosen.length) {
      remove(chosen);
    }
  }

  function dragOver(event: DragEvent) {
    if (!attached || !event.dataTransfer?.types.includes(DRAG_RESULTS)) return;
    event.preventDefault();
    dropping = true;
  }

  function dragLeave(event: DragEvent & { currentTarget: HTMLElement }) {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) dropping = false;
  }

  async function drop(event: DragEvent) {
    dropping = false;
    const data = event.dataTransfer?.getData(DRAG_RESULTS);
    if (!data) return;
    event.preventDefault();
    await run(() => api.listAdd(JSON.parse(data) as string[]));
  }

  async function run(action: () => Promise<unknown>) {
    const ok = await attempt(action);
    await attempt(onchanged);
    return ok;
  }

  function edit(row: ListRow, field: Field) {
    editing = { id: row.id, field };
    draft = original = row[field];
  }

  async function commit(row: ListRow, entered = false) {
    const current = editing;
    editing = null;
    if (!current || current.id !== row.id) return;
    const ids = targets(row);
    // Compare with the text at the start of editing: a live value may have moved
    // on. Enter on a selection still applies it to the other rows.
    if (draft === original && !(entered && current.field !== 'name' && ids.length > 1)) return;
    if (current.field === 'value') {
      await run(() => api.listSetValue(ids, draft));
    } else if (current.field === 'group') {
      await run(() => api.listSetGroup(ids, draft));
    } else {
      await run(() => api.listEdit(row.id, draft, row.group));
    }
  }

  function keys(event: KeyboardEvent, row: ListRow) {
    if (event.key === 'Enter') commit(row, true);
    if (event.key === 'Escape') editing = null;
  }

  async function addManual() {
    const ok = await run(() => api.listAddManual(newAddress, newName || 'New value', newType, newLength));
    if (ok) {
      adding = false;
      newAddress = '';
      newName = '';
    }
  }

  const focus = (node: HTMLInputElement) => {
    node.focus();
    node.select();
  };
</script>

{#snippet cell(row: ListRow, field: Field, placeholder: string)}
  <td ondblclick={() => edit(row, field)} class:mono={field === 'value'} title="Double-click to edit">
    {#if editing?.id === row.id && editing.field === field}
      <input use:focus aria-label={field} bind:value={draft} onkeydown={(e) => keys(e, row)} onblur={() => commit(row)} />
    {:else if row[field]}
      {#if field === 'value' && flagged.includes(row.id)}<Unlikely />{/if}{row[field]}
    {:else}
      <span class="dim">{placeholder}</span>
    {/if}
  </td>
{/snippet}

<section class="panel" class:dropping aria-label="Address list" ondragover={dragOver} ondragleave={dragLeave} ondrop={drop}>
  <div class="panel-head">
    Address list
    {#if chosen.length > 1}<span class="count">{chosen.length} selected: edits apply to all</span>{/if}
    <span class="spacer"></span>
    <button disabled={!attached} onclick={() => (adding = !adding)}>+ Add address</button>
  </div>

  {#if adding}
    <form onsubmit={(e) => { e.preventDefault(); addManual(); }}>
      <input class="mono" aria-label="Address" placeholder="Address or game.dll+1A2B" bind:value={newAddress} required />
      <input aria-label="Name" placeholder="Name" bind:value={newName} />
      <select aria-label="Value type" bind:value={newType}>
        {#each VALUE_TYPES as t (t.id)}<option value={t.id}>{t.label}</option>{/each}
      </select>
      {#if !isNumber(newType)}
        <input class="short" type="number" min="1" max="512" aria-label="Length in bytes" title="Length in bytes" bind:value={newLength} />
      {/if}
      <button class="primary" type="submit">Add</button>
    </form>
  {/if}

  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
  <div class="table-wrap" tabindex="0" role="region" aria-label="Saved addresses" bind:this={wrap} onkeydown={listKeys}>
    <table>
      <thead>
        <tr>
          <th style="width: 58px">Freeze</th>
          <th style="width: 20%">Name</th>
          <th style="width: 12%">Group</th>
          <th>Address</th>
          <th style="width: 80px">Type</th>
          <th style="width: 18%">Value</th>
          <th style="width: 34px"></th>
        </tr>
      </thead>
      <tbody>
        {#each entries as row, i (row.id)}
          <tr class:selected={chosen.includes(row.id)} onclick={(e) => select(e, i)}>
            <td>
              <input
                type="checkbox"
                aria-label="Freeze {row.name}"
                checked={row.frozen}
                disabled={!row.address}
                onchange={async (e) => {
                  const box = e.currentTarget;
                  if (!(await run(() => api.listFreeze(targets(row), box.checked)))) box.checked = row.frozen;
                }}
              />
            </td>
            {@render cell(row, 'name', 'unnamed')}
            {@render cell(row, 'group', '—')}
            <td class="mono" title={row.address ? `Now at ${row.address}` : 'Does not resolve'}>
              {#if row.stale}
                <span class="dim" title="From an earlier run of the game">{row.location} (old)</span>
              {:else}
                <span class:static={!/^[0-9A-F]+$/.test(row.location)}>{row.location}</span>
              {/if}
            </td>
            <td class="dim">{typeLabel(row.valueType)}</td>
            {@render cell(row, 'value', '')}
            <td><button class="ghost" aria-label="Remove {row.name}" onclick={() => remove(targets(row))}>✕</button></td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if !entries.length}
      <div class="empty">Drag scan results here, or double-click one.</div>
    {/if}
  </div>
  <div style="height: 8px; flex: none"></div>
</section>

<style>
  .dropping { border-color: var(--accent); background: #58a6ff14; }
  .count { color: var(--accent); text-transform: none; letter-spacing: 0; }
  form { display: flex; gap: 6px; padding: 0 8px 8px; }
  form input { flex: 1; }
  form input.short { flex: 0 0 70px; }
  td input:not([type='checkbox']) { width: 100%; padding: 0 4px; }
</style>
