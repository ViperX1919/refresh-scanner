<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import {
    api,
    DRAG_RESULTS,
    isNumber,
    VALUE_TYPES,
    type AutoEvent,
    type Compare,
    type CompareKind,
    type Row,
    type ValueType,
  } from './api';
  import AutoScan from './AutoScan.svelte';
  import KeyButton from './KeyButton.svelte';
  import { capture, HOTKEY_ACTIONS, matches, saveSettings, settings, type HotkeyAction } from './keys.svelte';
  import { unlikely } from './outliers';
  import Unlikely from './Unlikely.svelte';
  import { attempt, showError } from './toast.svelte';

  let { attached, onadded }: { attached: boolean; onadded: () => Promise<void> } = $props();

  const PAGE = 200;

  let valueType = $state<ValueType>('i32');
  let kind = $state<CompareKind>('exact');
  let value = $state('');
  let max = $state('');
  let writableOnly = $state(true);
  let includeMapped = $state(false);
  let aligned = $state(true);

  /** Number of results, or null before the first scan. */
  let count = $state<number | null>(null);
  let scanning = $state(false);
  let progress = $state(0);
  let page = $state(0);
  let rows = $state<Row[]>([]);
  let selected = $state<string[]>([]);
  let anchor = 0;
  /** Bumped whenever results change, so late replies are ignored. */
  let version = 0;

  const kinds = $derived.by((): [CompareKind, string][] => {
    const exact: [CompareKind, string] = ['exact', 'Exact value'];
    const between: [CompareKind, string] = ['between', 'Between'];
    if (count === null) {
      return isNumber(valueType) ? [exact, between, ['unknown', 'Unknown value']] : [exact];
    }
    const changes: [CompareKind, string][] = [['changed', 'Changed'], ['unchanged', 'Unchanged']];
    return isNumber(valueType)
      ? [exact, between, ['increased', 'Increased'], ['decreased', 'Decreased'], ...changes]
      : [exact, ...changes];
  });

  $effect(() => {
    if (!kinds.some(([k]) => k === kind)) kind = 'exact';
  });

  let autoRunning = $state(false);
  let autoEvent = $state<AutoEvent | null>(null);

  // Only for short lists: in a long unfiltered one, junk would set what is "normal".
  const flags = $derived(
    isNumber(valueType) && (count ?? 0) <= PAGE ? unlikely(rows.map((r) => r.value)) : [],
  );

  const needsValue = $derived(kind === 'exact' || kind === 'between');
  const pages = $derived(Math.max(1, Math.ceil((count ?? 0) / PAGE)));

  export function reset() {
    version++;
    count = null;
    rows = [];
    selected = [];
    page = 0;
    autoRunning = false;
    autoEvent = null;
  }

  export async function refresh() {
    if (scanning || !count) return;
    const mine = version;
    const next = await api.results(page * PAGE, PAGE);
    if (next && mine === version) rows = next;
  }

  function compare(use: CompareKind): Compare {
    if (use === 'exact') return { kind: use, value };
    if (use === 'between') return { kind: use, min: value, max };
    return { kind: use };
  }

  /** `use` overrides the selected scan type (hotkeys and auto scan). */
  async function scan(use?: CompareKind) {
    if (scanning || autoRunning || !attached) return;
    scanning = true;
    progress = 0;
    const mine = ++version;
    const timer = setInterval(async () => (progress = await api.scanProgress()), 150);
    const first = count === null;
    try {
      const options = { writable_only: writableOnly, include_mapped: includeMapped, aligned };
      const how = compare(use ?? kind);
      const done = first ? await api.firstScan(valueType, how, options) : await api.nextScan(how);
      // The process may have been switched while this was running.
      if (mine === version) {
        count = done.count;
        page = 0;
        rows = [];
        selected = [];
        // The usual next step after an unknown scan is to move and compare.
        if (kind === 'unknown' || use === 'unknown') kind = 'changed';
      }
    } catch (error) {
      // A failed first scan leaves no results; a failed next scan keeps them.
      if (first) reset();
      showError(error);
    } finally {
      clearInterval(timer);
      scanning = false;
    }
    await attempt(refresh);
  }

  async function newScan() {
    if (await attempt(api.newScan)) {
      reset();
      kind = 'exact';
    }
  }

  async function startAuto() {
    const keys = $state.snapshot(settings.auto[settings.preset]);
    if (!keys.up || !keys.down || scanning || !attached) return;
    if (count === null) {
      // Positions are floats in nearly every game.
      if (settings.preset !== 'custom') valueType = 'f32';
      await scan('unknown');
      if (count === null) return;
    }
    autoEvent = null;
    autoRunning = true;
    if (!(await attempt(() => api.startAuto(keys.up!, keys.down!)))) autoRunning = false;
  }

  async function stopAuto() {
    autoRunning = false;
    await attempt(api.stopAuto);
  }

  function onAuto(event: AutoEvent) {
    if (!autoRunning) return;
    autoEvent = event;
    if ((event.state === 'narrowed' || event.state === 'refreshed') && count !== event.count) {
      version++;
      page = 0;
      rows = [];
      selected = [];
      count = event.count;
    }
    if (event.state === 'stopped') {
      autoRunning = false;
      if (event.error) showError(event.error);
    }
  }

  function onHotkey(action: HotkeyAction) {
    // Not while choosing keys, or while typing in this app.
    const field = document.activeElement;
    const typing = document.hasFocus() && field instanceof HTMLInputElement && field.type !== 'checkbox';
    if (capture.active || typing || !count) return;
    if (!isNumber(valueType) && (action === 'increased' || action === 'decreased')) return;
    scan(action);
  }

  // The backend watches the keyboard, so hotkeys work while the game has focus.
  $effect(() => {
    const keys = $state.snapshot(settings.hotkeys);
    const hotkeys = HOTKEY_ACTIONS.flatMap(({ id }) => {
      const key = keys[id];
      return key ? [{ action: id, key }] : [];
    });
    attempt(() => api.setHotkeys(hotkeys));
  });

  onMount(() => {
    const subscriptions = [
      listen<AutoEvent>('auto', (e) => onAuto(e.payload)),
      listen<HotkeyAction>('hotkey', (e) => onHotkey(e.payload)),
    ];
    return () => subscriptions.forEach((s) => s.then((off) => off()));
  });

  /** Stops the web view reacting to a hotkey too (F7, for one, has its own use). */
  function swallow(event: KeyboardEvent) {
    if (HOTKEY_ACTIONS.some(({ id }) => matches(settings.hotkeys[id], event))) event.preventDefault();
  }

  function dragStart(event: DragEvent, address: string) {
    if (!selected.includes(address)) selected = [address];
    if (!event.dataTransfer) return;
    event.dataTransfer.setData(DRAG_RESULTS, JSON.stringify(selected));
    event.dataTransfer.effectAllowed = 'copy';
  }

  function tableKeys(event: KeyboardEvent) {
    if (event.ctrlKey && event.key.toLowerCase() === 'a') {
      event.preventDefault();
      selected = rows.map((r) => r.address);
    } else if (event.key === 'Escape') {
      selected = [];
    } else if (event.key === 'Enter' && selected.length) {
      add(selected);
    }
  }

  function select(event: MouseEvent, index: number) {
    const address = rows[index].address;
    if (event.shiftKey) {
      const [a, b] = [Math.min(anchor, index), Math.max(anchor, index)];
      selected = rows.slice(a, b + 1).map((r) => r.address);
      return;
    }
    anchor = index;
    if (event.ctrlKey) {
      selected = selected.includes(address) ? selected.filter((a) => a !== address) : [...selected, address];
    } else {
      selected = [address];
    }
  }

  async function add(addresses: string[]) {
    await attempt(async () => {
      await api.listAdd(addresses);
      await onadded();
    });
  }

  async function turn(delta: number) {
    page = Math.min(pages - 1, Math.max(0, page + delta));
    version++;
    rows = [];
    selected = [];
    await attempt(refresh);
  }

  const onEnter = (e: KeyboardEvent) => e.key === 'Enter' && scan();
</script>

<svelte:window onkeydown={swallow} />

<div class="scanner">
  <section class="panel">
    <div class="panel-head">
      Scan results
      <span class="spacer"></span>
      <span>Found: {count === null ? '–' : count.toLocaleString()}</span>
    </div>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
    <div class="table-wrap" tabindex="0" role="region" aria-label="Scan results" onkeydown={tableKeys}>
      <table>
        <thead><tr><th style="width: 46%">Address</th><th>Value</th><th>Previous</th></tr></thead>
        <tbody>
          {#each rows as row, i (row.address)}
            <tr
              class:selected={selected.includes(row.address)}
              draggable="true"
              ondragstart={(e) => dragStart(e, row.address)}
              onclick={(e) => select(e, i)}
              ondblclick={() => add([row.address])}
            >
              <td class="mono" class:static={row.module} title={row.address}>{row.module ?? row.address}</td>
              <td class="mono" class:changed={row.value !== row.previous}>
                {#if flags[i]}<Unlikely />{/if}{row.value}
              </td>
              <td class="mono dim">{row.previous}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      {#if count === null}
        <div class="empty">{attached ? 'Enter a value and press First scan.' : 'Select a process to start.'}</div>
      {:else if count === 0}
        <div class="empty">Nothing matched. Press New scan to start again.</div>
      {/if}
    </div>
    <div class="foot">
      <button disabled={!selected.length} onclick={() => add(selected)}>↓ Add to list</button>
      {#if selected.length > 1}<span class="dim">{selected.length} selected</span>{/if}
      <span class="spacer"></span>
      {#if pages > 1}
        <button disabled={page === 0} onclick={() => turn(-1)} aria-label="Previous page">‹</button>
        <span class="dim">{page + 1} / {pages.toLocaleString()}</span>
        <button disabled={page >= pages - 1} onclick={() => turn(1)} aria-label="Next page">›</button>
      {/if}
    </div>
  </section>

  <section class="panel controls">
    <div class="buttons">
      <button class:primary={count === null} disabled={!attached || scanning || count !== null} onclick={() => scan()}>
        First scan
      </button>
      <button class:primary={count !== null} disabled={!attached || scanning || autoRunning || !count} onclick={() => scan()}>
        Next scan
      </button>
      <button disabled={scanning || count === null} onclick={newScan}>New scan</button>
    </div>

    {#if needsValue}
      <input class="mono" aria-label="Value" placeholder={kind === 'between' ? 'From' : 'Value'} bind:value onkeydown={onEnter} />
      {#if kind === 'between'}
        <input class="mono" aria-label="Upper value" placeholder="To" bind:value={max} onkeydown={onEnter} />
      {/if}
    {/if}

    <label class="field">
      <span>Scan type</span>
      <select bind:value={kind}>
        {#each kinds as [id, label] (id)}<option value={id}>{label}</option>{/each}
      </select>
    </label>
    <label class="field">
      <span>Value type</span>
      <select bind:value={valueType} disabled={count !== null}>
        {#each VALUE_TYPES as t (t.id)}<option value={t.id}>{t.label}</option>{/each}
      </select>
    </label>

    {#if scanning}
      <div class="progress">
        <progress value={progress} max="1"></progress>
        <button onclick={() => attempt(api.cancelScan)}>Cancel</button>
      </div>
    {/if}

    <details open>
      <summary>Auto scan</summary>
      <AutoScan
        running={autoRunning}
        event={autoEvent}
        disabled={!attached || scanning || count === 0 || (count !== null && !isNumber(valueType))}
        onstart={startAuto}
        onstop={stopAuto}
      />
    </details>

    <details>
      <summary>Hotkeys (also work in the game)</summary>
      <div class="hotkeys">
        {#each HOTKEY_ACTIONS as action (action.id)}
          <span>{action.label}</span>
          <KeyButton
            label="Hotkey for {action.label}"
            modifiers
            value={settings.hotkeys[action.id]}
            onchange={(key) => {
              settings.hotkeys[action.id] = key;
              saveSettings();
            }}
          />
        {/each}
      </div>
    </details>

    <details>
      <summary>Options</summary>
      <fieldset disabled={count !== null}>
        <label class="check"><input type="checkbox" bind:checked={writableOnly} /> Writable memory only</label>
        <label class="check"><input type="checkbox" bind:checked={aligned} /> Aligned (faster)</label>
        <label class="check"><input type="checkbox" bind:checked={includeMapped} /> Include mapped files</label>
      </fieldset>
    </details>
  </section>
</div>

<style>
  .scanner { display: grid; grid-template-columns: minmax(0, 1fr) 300px; gap: 8px; min-height: 0; }
  .foot { display: flex; align-items: center; gap: 8px; padding: 8px; }
  .controls { padding: 10px; gap: 8px; overflow: auto; }
  .controls > :global(*) { flex: none; }
  details { border-top: 1px solid var(--line); padding-top: 8px; }
  summary { cursor: pointer; color: var(--dim); margin-bottom: 4px; }
  .hotkeys { display: grid; grid-template-columns: 90px 1fr; align-items: center; gap: 6px; color: var(--dim); }
  .hotkeys :global(button) { color: var(--text); }
  .buttons { display: grid; grid-template-columns: repeat(3, 1fr); gap: 6px; }
  .buttons button { padding-inline: 4px; }
  .field { display: grid; grid-template-columns: 80px 1fr; align-items: center; gap: 8px; color: var(--dim); }
  .field select { color: var(--text); }
  fieldset { border: 0; padding: 0; margin: 0; display: grid; gap: 6px; }
  fieldset:disabled { opacity: 0.5; }
  .check { display: flex; align-items: center; gap: 6px; }
  .progress { display: flex; align-items: center; gap: 8px; }
  progress { flex: 1; accent-color: var(--accent); }
</style>
