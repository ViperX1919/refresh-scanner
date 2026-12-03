<script lang="ts">
  import { tick } from 'svelte';
  import {
    api,
    DRAG_RESULTS,
    isNumber,
    typeLabel,
    VALUE_TYPES,
    type ListRow,
    type Order,
    type PointerJob,
    type ValueType,
  } from './api';
  import { onEmptySpace, copied, copyRows, copyText, elsewhere, isCopiedRows, lines, pane } from './clipboard';
  import ContextMenu, { type Menu } from './ContextMenu.svelte';
  import Icon from './Icon.svelte';
  import SortHeader from './SortHeader.svelte';
  import { compareCells, nextOrder } from './sort';
  import { unlikely } from './outliers';
  import { attempt, showError, showNote } from './toast.svelte';
  import Unlikely from './Unlikely.svelte';

  let {
    entries,
    attached,
    onchanged,
    onbind,
    boundKeys,
    jobs,
    onpointer,
    oninspect,
    selected = $bindable([]),
  }: {
    entries: ListRow[];
    attached: boolean;
    onchanged: () => Promise<void>;
    /** Opens the keybinds menu for the selected rows. */
    onbind: () => void;
    /** Key names bound to each entry id. */
    boundKeys: Record<number, string[]>;
    /** Entries with a pointer search. */
    jobs: PointerJob[];
    /** Opens the pointer finder for an entry. */
    onpointer: (id: number) => void;
    /** Opens the watcher or the memory view for an entry. */
    oninspect: (id: number, tab: 'writes' | 'memory') => void;
    selected?: number[];
  } = $props();

  type Field = 'name' | 'group' | 'value';
  let editing = $state<{ id: number; field: Field } | null>(null);
  let draft = $state('');
  /** Something was typed, so leaving the box writes it. */
  let touched = $state(false);

  let adding = $state(false);
  let newAddress = $state('');
  let newName = $state('');
  let newType = $state<ValueType>('i32');
  let newLength = $state(16);

  type Column = 'name' | 'group' | 'location' | 'valueType' | 'value';
  let order = $state<Order<Column> | null>(null);
  /** Ids in sorted order, fixed at the click so rows don't jump as values move. */
  let ranking = $state<number[]>([]);

  const shown = $derived.by(() => {
    if (!order) return entries;
    const rank = (id: number) => {
      const at = ranking.indexOf(id);
      return at < 0 ? ranking.length : at;
    };
    return [...entries].sort((a, b) => rank(a.id) - rank(b.id));
  });

  function sortBy(by: Column) {
    order = nextOrder(order, by);
    if (!order) return;
    const { descending } = order;
    ranking = [...entries].sort((a, b) => compareCells(a[by], b[by], descending)).map((e) => e.id);
  }

  let anchor = 0;
  /** The selection as it was before the last plain click narrowed it. */
  let before: number[] = [];
  let dropping = $state(false);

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

  /** Each group keeps its own map colour. */
  const HUES = ['var(--course)', 'var(--live)', 'var(--water)', 'var(--good)', 'var(--contour)'];
  const groups = $derived([...new Set(entries.map((e) => e.group).filter(Boolean))].sort());
  const hue = (group: string) => HUES[groups.indexOf(group) % HUES.length];

  function select(event: MouseEvent, index: number) {
    if (event.target instanceof HTMLInputElement || event.target instanceof HTMLButtonElement) return;
    const id = shown[index].id;
    if (event.shiftKey) {
      before = [];
      const [a, b] = [Math.min(anchor, index), Math.max(anchor, index)];
      selected = shown.slice(a, b + 1).map((e) => e.id);
      return;
    }
    anchor = index;
    if (event.ctrlKey) {
      before = [];
      selected = chosen.includes(id) ? chosen.filter((s) => s !== id) : [...chosen, id];
    } else if (event.detail < 2) {
      // A click switches to that row. A double-click puts the group back (see
      // `edit`), so several can still be changed at once.
      before = chosen;
      selected = [id];
    }
  }

  const beside = (id: number, direction: -1 | 1) =>
    run(async () => (selected = [await api.listAddNeighbour(id, direction)]));

  const remove = (ids: number[]) => run(() => api.listRemove(ids));

  /** The selected rows, in the order they are shown. */
  const picked = () => shown.filter((e) => chosen.includes(e.id));

  let menu = $state<Menu | null>(null);

  function copySelected(event?: ClipboardEvent) {
    const rows = picked();
    const ids = rows.map((r) => r.id);
    copyRows(rows.map((r) => r.value), () => api.listCopy(ids), event);
  }

  /** Adds the copied rows again, even though they are already listed. */
  async function pasteRows() {
    await run(async () => (selected = await api.listPaste()));
  }

  /** One line goes to every selected row; several go one to each. */
  async function writeValues(values: string[]) {
    const rows = picked();
    if (!rows.length) return;
    if (values.length === 1) {
      await run(() => api.listSetValue(rows.map((r) => r.id), values[0]));
    } else if (values.length === rows.length) {
      await run(async () => {
        for (const [i, row] of rows.entries()) await api.listSetValue([row.id], values[i]);
      });
    } else {
      showError(`${values.length} values were copied but ${rows.length} rows are selected`);
    }
  }

  let refinding = $state(false);
  const lost = $derived(entries.filter((e) => e.stale && e.canRefind));

  /** Looks for values whose address has gone by what lay around them. */
  async function refind(ids: number[]) {
    refinding = true;
    try {
      await attempt(async () => showNote(await api.listRefind(ids)));
      await attempt(onchanged);
    } finally {
      refinding = false;
    }
  }

  function openMenu(event: MouseEvent, row?: ListRow) {
    // Text boxes keep their own menu.
    if (event.target instanceof HTMLInputElement && event.target.type !== 'checkbox') return;
    event.preventDefault();
    event.stopPropagation();
    if (row && !chosen.includes(row.id)) selected = [row.id];
    const rows = row ? picked() : [];
    const values = copied.text;
    const items = rows.length
      ? [
          { label: 'Copy', hint: 'Ctrl+C', action: () => copySelected() },
          ...(values
            ? [
                { label: 'Paste as new rows', hint: 'Ctrl+V', action: pasteRows },
                { label: 'Write copied value here', action: () => writeValues(lines(values)) },
              ]
            : []),
          { label: 'Copy address', action: () => copyText(rows.map((r) => r.address ?? r.location)) },
          ...(rows.length === 1
            ? [
                { label: 'Find a stable pointer', action: () => onpointer(rows[0].id) },
                ...(rows[0].address
                  ? [
                      { label: 'What writes this…', action: () => oninspect(rows[0].id, 'writes') },
                      { label: 'Memory around it…', action: () => oninspect(rows[0].id, 'memory') },
                    ]
                  : []),
                // X sits just before Y, so one working pointer gives both.
                { label: 'Add the value just before', hint: 'X from Y', action: () => beside(rows[0].id, -1) },
                { label: 'Add the value just after', hint: 'Y from X', action: () => beside(rows[0].id, 1) },
              ]
            : []),
          ...(rows.some((r) => r.stale && r.canRefind)
            ? [{ label: 'Find again by what is around it', action: () => refind(rows.map((r) => r.id)) }]
            : []),
          { label: 'Bind to keys…', action: onbind },
          { label: 'Delete', hint: 'Del', action: () => remove(rows.map((r) => r.id)) },
        ]
      : values
        ? [{ label: 'Paste as new rows', hint: 'Ctrl+V', action: pasteRows }]
        : [];
    if (items.length) menu = { x: event.clientX, y: event.clientY, items };
  }

  // Listening on the window: focus is often nowhere in particular.
  function onCopy(event: ClipboardEvent) {
    if (pane.last === 'list' && chosen.length && !elsewhere(event)) copySelected(event);
  }

  function onPaste(event: ClipboardEvent) {
    if (!attached || elsewhere(event)) return;
    const text = event.clipboardData?.getData('text/plain') ?? '';
    if (isCopiedRows(text)) {
      // Rows copied here (or from the scan results) are added again.
      event.preventDefault();
      pasteRows();
    } else if (text && pane.last === 'list' && chosen.length) {
      // Text from somewhere else is a value for the selected rows.
      event.preventDefault();
      writeValues(lines(text));
    }
  }

  function listKeys(event: KeyboardEvent) {
    if (pane.last !== 'list' || elsewhere(event)) return;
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
    if (before.includes(row.id)) selected = before;
    editing = { id: row.id, field };
    draft = row[field];
    touched = false;
  }

  async function commit(row: ListRow) {
    const current = editing;
    editing = null;
    // Untouched boxes change nothing: a live value may have moved on meanwhile.
    if (!current || current.id !== row.id || !touched) return;
    const ids = targets(row);
    if (current.field === 'value') {
      await run(() => api.listSetValue(ids, draft));
    } else if (current.field === 'group') {
      await run(() => api.listSetGroup(ids, draft));
    } else {
      await run(() => api.listEdit(row.id, draft, row.group));
    }
  }

  function keys(event: KeyboardEvent, row: ListRow) {
    if (event.key === 'Enter') commit(row);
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
    // The text is only filled in after this runs, so select once it is there.
    tick().then(() => node.select());
  };

  /** Another selected row that the open editor will also write to. */
  const mirrored = (row: ListRow, field: Field) =>
    field !== 'name' &&
    editing?.field === field &&
    editing.id !== row.id &&
    chosen.includes(editing.id) &&
    chosen.includes(row.id);
</script>

{#snippet marker(row: ListRow)}
  {@const job = jobs.find((j) => j.id === row.id)}
  {#if job}
    <button
      class="ghost marker"
      class:proven={job.restarts > 0}
      aria-label="Pointer finder for {row.name}"
      title={job.restarts ? `Pointer survived ${job.restarts} restart(s)` : 'Pointer search not finished'}
      onclick={() => onpointer(row.id)}
      ondblclick={(e) => e.stopPropagation()}
    >
      <Icon name="pointer" />
    </button>
  {/if}
{/snippet}

{#snippet cell(row: ListRow, field: Field, placeholder: string)}
  <td ondblclick={() => edit(row, field)} class={['edit-' + field, { mono: field === 'value' }]} title="Double-click to edit">
    {#if editing?.id === row.id && editing.field === field}
      <input
        class="editor"
        use:focus
        aria-label={field}
        bind:value={draft}
        oninput={() => (touched = true)}
        onkeydown={(e) => keys(e, row)}
        onblur={() => commit(row)}
      />
    {:else if mirrored(row, field)}
      <!-- Looks selected until typing starts, then shows what will be written. -->
      <span class="mirror">{#if touched}{draft}{:else}<mark>{row[field]}</mark>{/if}</span>
    {:else if row[field]}
      {#if field === 'name'}{@render marker(row)}{/if}
      {#if field === 'group'}<span class="swatch" style:background={hue(row.group)}></span>{/if}
      {#if field === 'value' && flagged.includes(row.id)}<Unlikely />{/if}{row[field]}
    {:else}
      <span class="dim">{placeholder}</span>
    {/if}
  </td>
{/snippet}

<!-- Not while editing: the click that closes the box must not drop who it writes to. -->
<svelte:window onpointerdown={(e) => !editing && onEmptySpace(e) && (selected = [])} onkeydown={listKeys} oncopy={onCopy} onpaste={onPaste} />

<section
  class="panel"
  class:dropping
  aria-label="Address list"
  ondragover={dragOver}
  ondragleave={dragLeave}
  ondrop={drop}
  onpointerdowncapture={() => (pane.last = 'list')}
>
  <div class="panel-head">
    <h2>Saved</h2>
    <!-- One line always: a taller heading would move the rows mid double-click. -->
    {#if chosen.length > 1}
      <span class="count" title="Edits apply to all of them">{chosen.length} selected</span>
    {/if}
    <span class="spacer"></span>
    <button
      disabled={!attached || chosen.length !== 1}
      title="Select one saved value, then find a pointer that survives restarts"
      onclick={() => onpointer(chosen[0])}
    >
      <Icon name="pointer" />Find pointer
    </button>
    {#if lost.length}
      <button
        class="primary"
        disabled={refinding}
        title="These addresses no longer work. Searches the game's memory for what lay around each one"
        onclick={() => refind(lost.map((e) => e.id))}
      >
        {refinding ? 'Searching…' : `Find again (${lost.length})`}
      </button>
    {/if}
    <button disabled={!attached} onclick={() => (adding = !adding)}><Icon name="plus" />Add address</button>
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
  <div class="table-wrap" tabindex="0" role="region" aria-label="Saved addresses" oncontextmenu={(e) => openMenu(e)}>
    <table>
      <thead>
        <tr>
          <th class="freeze" title="Freeze"><Icon name="frozen" /></th>
          <SortHeader label="Name" column="name" width="19%" class="c-name" {order} onsort={sortBy} />
          <SortHeader label="Group" column="group" width="14%" class="c-group" {order} onsort={sortBy} />
          <SortHeader label="Address" column="location" class="wide" {order} onsort={sortBy} />
          <SortHeader label="Type" column="valueType" width="78px" class="wide" {order} onsort={sortBy} />
          <SortHeader label="Value" column="value" width="19%" class="c-value" {order} onsort={sortBy} />
          <th class="bound">Keys</th>
          <th class="remove"></th>
        </tr>
      </thead>
      <tbody>
        {#each shown as row, i (row.id)}
          <tr
            class:selected={chosen.includes(row.id)}
            class:frozen={row.frozen}
            title={row.address ? `${row.location}, ${typeLabel(row.valueType)}` : `${row.location} (not available)`}
            onclick={(e) => select(e, i)}
            oncontextmenu={(e) => openMenu(e, row)}
          >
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
            <td class="mono wide" title={row.address ? `Now at ${row.address}` : 'Does not resolve'}>
              {#if row.stale}
                <span class="dim" title="From an earlier run of the game">{row.location} (old)</span>
              {:else}
                <span class:static={!/^[0-9A-F]+$/.test(row.location)}>{row.location}</span>
              {/if}
            </td>
            <td class="dim wide">{typeLabel(row.valueType)}</td>
            {@render cell(row, 'value', '')}
            <td class="bound">
              {#each boundKeys[row.id] ?? [] as label (label)}<kbd>{label}</kbd>{/each}
            </td>
            <td class="remove">
              <button class="ghost danger" aria-label="Remove {row.name}" onclick={() => remove(targets(row))}>
                <Icon name="close" size={12} />
              </button>
            </td>
          </tr>
        {/each}
      </tbody>
    </table>
    {#if !entries.length}
      <div class="empty">Nothing saved. Drag a scan result here, or double-click one.</div>
    {/if}
  </div>
</section>

{#if menu}<ContextMenu {menu} onclose={() => (menu = null)} />{/if}

<style>
  .panel { flex: 1; container-type: inline-size; border: 1px solid transparent; }
  .dropping { border-color: var(--course); background: #e45cc01c; }
  .count { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--live); }
  form { display: flex; flex-wrap: wrap; gap: 6px; padding-bottom: 8px; }
  form input { flex: 1 1 100px; }
  form input.short { flex: 0 0 70px; }
  .freeze { width: 38px; }
  .bound { width: 74px; }
  .remove { width: 36px; padding-inline: 4px; text-overflow: clip; }
  /* The editor and its copies stay readable on a selected (yellow) row, and keep
     the row's height. */
  tbody td input.editor,
  tbody td .mirror {
    display: block;
    width: 100%;
    height: 22px;
    margin-block: -2px;
    padding: 0 4px;
    overflow: hidden;
    line-height: 20px;
    background: var(--deep);
    color: var(--text);
    border: 1px solid var(--course);
    border-radius: 2px;
    outline: none;
  }
  tbody td input.editor { box-shadow: 0 0 0 1px var(--course); }
  tbody td .mirror mark { background: var(--course); color: var(--on-course); }
  tr.frozen:not(.selected) :global(.edit-value) { color: var(--water); }
  .edit-value { font-size: 14px; }
  tbody td button.marker { padding: 0; margin: -2px 5px -2px -2px; vertical-align: middle; color: var(--course); }
  tbody td button.marker.proven { color: var(--good); }
  tbody tr.selected td button.marker { color: var(--on-live); }
  tbody td button.marker:hover:not(:disabled) { background: transparent; }
  .swatch { display: inline-block; width: 8px; height: 8px; border-radius: 50%; margin-right: 6px; }
  kbd { display: inline-block; min-width: 19px; margin-right: 3px; padding: 0 4px; text-align: center; border: 1px solid currentColor; border-radius: 3px; font: 600 11px var(--mono); }

  /* In a narrow column the address and type move into each row's tooltip. */
  @container (max-width: 640px) {
    .panel :global(.wide) { display: none; }
    .panel :global(th.c-name) { width: 24% !important; }
    .panel :global(th.c-group) { width: 23% !important; }
    .panel :global(th.c-value) { width: auto !important; }
    th, td { padding-inline: 7px; }
    .bound { width: 48px; }
    .freeze { width: 32px; }
    .remove { width: 32px; padding-inline: 2px; }
  }
  @container (max-width: 360px) {
    .bound { display: none; }
  }
</style>
