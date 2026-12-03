<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import {
    api,
    DRAG_RESULTS,
    isNumber,
    SORT_LIMIT,
    VALUE_TYPES,
    type AutoEvent,
    type Compare,
    type CompareKind,
    type Direction,
    type Order,
    type Row,
    type ValueType,
    type PointerJob,
  } from './api';
  import AutoScan from './AutoScan.svelte';
  import KeyButton from './KeyButton.svelte';
  import { onEmptySpace, copyRows, copyText, elsewhere, pane } from './clipboard';
  import ContextMenu, { type Menu } from './ContextMenu.svelte';
  import Icon from './Icon.svelte';
  import SortHeader from './SortHeader.svelte';
  import Trail, { type Point } from './Trail.svelte';
  import { nextOrder } from './sort';
  import {
    autoKeys,
    capture,
    HOTKEY_ACTIONS,
    matches,
    saveSettings,
    settings,
    type HotkeyAction,
  } from './keys.svelte';
  import { unlikely } from './outliers';
  import Unlikely from './Unlikely.svelte';
  import { attempt, showError, showNote } from './toast.svelte';

  let {
    attached,
    onadded,
    jobs,
    onpointer,
    onconfirm,
  }: {
    attached: boolean;
    onadded: () => Promise<void>;
    /** Pointer searches that a result here could confirm. */
    jobs: PointerJob[];
    /** Saves this address and looks for a pointer to it. */
    onpointer: (address: string) => void;
    /** Says that a search's value is really at this address. */
    onconfirm: (id: number, address: string) => void;
  } = $props();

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
  let direction = $state<Direction>('paused');

  // Only for short lists: in a long unfiltered one, junk would set what is "normal".
  const flags = $derived(
    isNumber(valueType) && (count ?? 0) <= PAGE ? unlikely(rows.map((r) => r.value)) : [],
  );

  /** One control point per pass that changed the list. */
  let trail = $state<Point[]>([]);

  function record(label: string, left: number) {
    const last = trail.at(-1);
    if (!last || last.count !== left) trail.push({ kind: label, count: left });
  }

  function describe(how: Compare) {
    if (how.kind === 'exact') return `= ${how.value}`;
    if (how.kind === 'between') return `${how.min || 'any'} to ${how.max || 'any'}`;
    return how.kind === 'clean' ? 'cleaned' : how.kind;
  }

  const TABS = [
    ['auto', 'Auto scan'],
    ['clean', 'Clean list'],
    ['hotkeys', 'Hotkeys'],
    ['options', 'Options'],
  ] as const;
  let tab = $state<(typeof TABS)[number][0]>('auto');

  type Column = 'address' | 'value' | 'previous';
  let order = $state<Order<Column> | null>(null);
  const sortable = $derived((count ?? 0) <= SORT_LIMIT);

  // A range scan keeps only what fits, so junk and zeros are skipped by default.
  let rangeJunk = $state(true);
  let rangeZeros = $state(true);
  let cleanMin = $state('-1000');
  let cleanMax = $state('1000');
  let cleanJunk = $state(true);
  let cleanZeros = $state(false);

  async function sortBy(by: Column) {
    if (!sortable) {
      showError(`Sorting works up to ${SORT_LIMIT.toLocaleString()} results. Use Clean list or scan more first.`);
      return;
    }
    order = nextOrder(order, by);
    page = 0;
    version++;
    selected = [];
    await attempt(refresh);
  }

  const needsValue = $derived(kind === 'exact' || kind === 'between');
  const pages = $derived(Math.max(1, Math.ceil((count ?? 0) / PAGE)));

  export function reset() {
    version++;
    trail = [];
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
    const next = await api.results(page * PAGE, PAGE, $state.snapshot(order));
    if (next && mine === version) rows = next;
  }

  function compare(use: CompareKind): Compare {
    if (use === 'exact') return { kind: use, value };
    if (use === 'between') return { kind: use, min: value, max, junk: rangeJunk, zeros: rangeZeros };
    return { kind: use };
  }

  /** `use` overrides the selected scan type (hotkeys, auto scan, Clean list). */
  async function scan(use?: CompareKind | Compare) {
    if (scanning || autoRunning || !attached) return;
    scanning = true;
    progress = 0;
    const mine = ++version;
    const timer = setInterval(async () => (progress = await api.scanProgress()), 150);
    const first = count === null;
    try {
      const options = { writable_only: writableOnly, include_mapped: includeMapped, aligned };
      let how = typeof use === 'object' ? use : compare(use ?? kind);
      let done;
      try {
        done = first ? await api.firstScan(valueType, how, options) : await api.nextScan(how);
      } catch (error) {
        // Too much memory to keep every value: keep only the ones that look real.
        if (!first || how.kind !== 'unknown' || !isNumber(valueType) || !String(error).includes('would need')) throw error;
        showNote('Too much memory to keep every value, so zeros and junk were left out');
        how = { kind: 'between', min: '', max: '', junk: true, zeros: true };
        done = await api.firstScan(valueType, how, options);
      }
      // The process may have been switched while this was running.
      if (mine === version) {
        count = done.count;
        record(first && how.kind === 'unknown' ? 'unknown value' : describe(how), done.count);
        page = 0;
        rows = [];
        selected = [];
        // The usual next step after an unknown scan is to move and compare.
        // Not "changed": it keeps far too much.
        if (kind === 'unknown' || use === 'unknown') kind = 'increased';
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

  const cleanList = () =>
    scan({ kind: 'clean', min: cleanMin, max: cleanMax, junk: cleanJunk, zeros: cleanZeros });

  async function newScan() {
    if (await attempt(api.newScan)) {
      reset();
      kind = 'exact';
    }
  }

  async function startAuto() {
    const keys = autoKeys(settings.preset);
    if (!keys.up.length || !keys.down.length || scanning || !attached) return;
    if (count === null) {
      // Positions are floats in nearly every game.
      if (settings.preset !== 'custom') valueType = 'f32';
      await scan('unknown');
      if (count === null) return;
    }
    autoEvent = null;
    direction = 'paused';
    autoRunning = true;
    if (!(await attempt(() => api.startAuto(keys.up, keys.down, settings.walk)))) autoRunning = false;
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
      if (event.state === 'narrowed') record(event.filter, event.count);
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
      listen<Direction>('movement', (e) => (direction = e.payload)),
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

  /** The selected rows, in the order they are shown. */
  const picked = () => rows.filter((r) => selected.includes(r.address));

  let menu = $state<Menu | null>(null);

  function copySelected(event?: ClipboardEvent) {
    const chosen = picked();
    const addresses = chosen.map((r) => r.address);
    copyRows(chosen.map((r) => r.value), () => api.listCopyResults(addresses), event);
  }

  function openMenu(event: MouseEvent, address: string) {
    event.preventDefault();
    if (!selected.includes(address)) selected = [address];
    const chosen = picked();
    menu = {
      x: event.clientX,
      y: event.clientY,
      items: [
        { label: 'Copy value', hint: 'Ctrl+C', action: () => copySelected() },
        { label: 'Copy address', action: () => copyText(chosen.map((r) => r.address)) },
        { label: 'Add to list', hint: 'Enter', action: () => add(chosen.map((r) => r.address)) },
        {
          label: chosen.length > 1 ? `Ignore ${chosen.length} results` : 'Ignore result',
          hint: 'Del',
          action: () => ignore(chosen.map((r) => r.address)),
        },
        ...(chosen.length === 1
          ? [
              { label: 'Find a stable pointer', action: () => onpointer(address) },
              ...jobs
                .filter((j) => j.restarts < 2)
                .map((j) => ({ label: `This is ${j.name} (finish pointer)`, action: () => onconfirm(j.id, address) })),
            ]
          : []),
      ],
    };
  }

  // Listening on the window: focus is often nowhere in particular.
  function onCopy(event: ClipboardEvent) {
    if (pane.last === 'results' && selected.length && !elsewhere(event)) copySelected(event);
  }

  function tableKeys(event: KeyboardEvent) {
    if (pane.last !== 'results' || elsewhere(event)) return;
    if (event.ctrlKey && event.key.toLowerCase() === 'a') {
      event.preventDefault();
      selected = rows.map((r) => r.address);
    } else if (event.key === 'Escape') {
      selected = [];
    } else if (event.key === 'Delete' && selected.length && !scanning) {
      ignore(selected);
    } else if (event.key === 'Enter' && selected.length && !(event.target instanceof HTMLButtonElement)) {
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

  /** Takes results out of this scan: they stay gone until New scan. */
  async function ignore(addresses: string[]) {
    await attempt(async () => {
      const done = await api.ignoreResults($state.snapshot(addresses));
      version++;
      count = done.count;
      rows = rows.filter((r) => !addresses.includes(r.address));
      selected = [];
      record('ignored', done.count);
      page = Math.min(page, Math.max(0, Math.ceil(done.count / PAGE) - 1));
      await refresh();
    });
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

  /** One line that always says what to do next. */
  const next = $derived.by(() => {
    if (!attached) return 'Select the game to start.';
    if (autoRunning) {
      return settings.walk ? 'Walking. Click into the game and leave the keyboard alone.' : 'Click into the game and walk, then stop.';
    }
    if (count === null) return 'Know the value? Type it and press First scan. For a position, start Auto scan.';
    if (count === 0) return 'Nothing matched. Start a new scan.';
    if (count <= PAGE) return 'Drag a result to the saved list, or double-click it. Or scan again to narrow more.';
    return 'Change the value in the game, then say what happened to it and press Next scan.';
  });
</script>

<svelte:window onpointerdown={(e) => onEmptySpace(e) && (selected = [])}
  onkeydown={(e) => {
    swallow(e);
    tableKeys(e);
  }}
  oncopy={onCopy}
/>

<div class="trail-area"><Trail points={trail} {count} /></div>

<div class="scanner">
  <section class="controls" aria-label="Scan">
    <div class="bar">
      {#if needsValue}
        <input class="mono value" aria-label="Value" placeholder={kind === 'between' ? 'From (any)' : 'Value'} bind:value onkeydown={onEnter} />
        {#if kind === 'between'}
          <input class="mono value" aria-label="Upper value" placeholder="To (any)" bind:value={max} onkeydown={onEnter} />
        {/if}
      {/if}
      <select aria-label="Scan type" class="kind" bind:value={kind}>
        {#each kinds as [id, label] (id)}<option value={id}>{label}</option>{/each}
      </select>
      <select aria-label="Value type" bind:value={valueType} disabled={count !== null}>
        {#each VALUE_TYPES as t (t.id)}<option value={t.id}>{t.label}</option>{/each}
      </select>
      {#if count === null}
        <button class="primary go" disabled={!attached || scanning} onclick={() => scan()}>First scan</button>
      {:else}
        <button class="primary go" disabled={!attached || scanning || autoRunning || !count} onclick={() => scan()}>
          Next scan
        </button>
      {/if}
      {#if count !== null}
        <!-- Set apart: it throws the results away. -->
        <button class="reset danger" disabled={scanning} onclick={newScan}>New scan</button>
      {/if}
    </div>

    {#if kind === 'between' && isNumber(valueType)}
      <div class="line">
        <label class="check"><input type="checkbox" bind:checked={rangeJunk} /> Skip junk (NaN, 1e-41)</label>
        <label class="check"><input type="checkbox" bind:checked={rangeZeros} /> Skip zeros</label>
        <span class="dim">Leave From or To blank for no limit</span>
      </div>
    {/if}

    {#if scanning}
      <div class="progress">
        <progress aria-label="Scan progress" value={progress} max="1"></progress>
        <button onclick={() => attempt(api.cancelScan)}>Cancel</button>
      </div>
    {:else}
      <p class="next">{next}</p>
    {/if}

    <div class="tabs" role="tablist" aria-label="Scan tools">
      {#each TABS as [id, label] (id)}
        <button role="tab" id="tab-{id}" aria-selected={tab === id} aria-controls="pane-{id}" onclick={() => (tab = id)}>
          {label}
          {#if id === 'auto' && autoRunning}<span class="running" title="Running"></span>{/if}
        </button>
      {/each}
    </div>

    <div class="pane" role="tabpanel" id="pane-{tab}" aria-labelledby="tab-{tab}">
      <div hidden={tab !== 'auto'}>
        <AutoScan
          running={autoRunning}
          event={autoEvent}
          {direction}
          disabled={!attached || scanning || count === 0 || (count !== null && !isNumber(valueType))}
          onstart={startAuto}
          onstop={stopAuto}
        />
      </div>

      {#if tab === 'clean'}
        {#if count && isNumber(valueType)}
          <!-- Two rows on purpose, so nothing wraps wherever it runs out of room. -->
          <div class="clean">
            <div class="line">
              <span class="dim">Keep from</span>
              <input class="mono range" aria-label="Lowest value to keep" placeholder="Lowest" bind:value={cleanMin} />
              <span class="dim">to</span>
              <input class="mono range" aria-label="Highest value to keep" placeholder="Highest" bind:value={cleanMax} />
              <button
                disabled={!attached || scanning || autoRunning}
                title="Removes results outside this range, using the values from the last scan"
                onclick={cleanList}
              >
                Clean list
              </button>
            </div>
            <div class="line">
              <label class="check"><input type="checkbox" bind:checked={cleanJunk} /> Remove junk (NaN, 1e-41)</label>
              <label class="check"><input type="checkbox" bind:checked={cleanZeros} /> Remove zeros</label>
            </div>
          </div>
        {:else}
          <p class="dim">After a first scan with a number type, this removes results outside a range.</p>
        {/if}
      {:else if tab === 'hotkeys'}
        <div class="line">
          {#each HOTKEY_ACTIONS as action (action.id)}
            <span class="hotkey">
              <Icon name={action.id} />
              {action.label}
              <KeyButton
                label="Hotkey for {action.label}"
                modifiers
                value={settings.hotkeys[action.id]}
                onchange={(key) => {
                  settings.hotkeys[action.id] = key;
                  saveSettings();
                }}
              />
            </span>
          {/each}
          <span class="dim">These scan from inside the game.</span>
        </div>
      {:else if tab === 'options'}
        <fieldset class="line" disabled={count !== null}>
          <label class="check"><input type="checkbox" bind:checked={writableOnly} /> Writable memory only</label>
          <label class="check"><input type="checkbox" bind:checked={aligned} /> Aligned (faster)</label>
          <label class="check"><input type="checkbox" bind:checked={includeMapped} /> Include mapped files</label>
          {#if count !== null}<span class="dim">Start a new scan to change these.</span>{/if}
        </fieldset>
      {/if}
    </div>
  </section>

  <section class="panel results" onpointerdowncapture={() => (pane.last = 'results')}>
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <div class="table-wrap" tabindex="0" role="region" aria-label="Scan results">
      <table>
        <thead>
          <tr>
            <SortHeader label="Address" column="address" width="46%" order={sortable ? order : null} onsort={sortBy} />
            <SortHeader label="Value" column="value" order={sortable ? order : null} onsort={sortBy} />
            <SortHeader label="Previous" column="previous" order={sortable ? order : null} onsort={sortBy} />
          </tr>
        </thead>
        <tbody>
          {#each rows as row, i (row.address)}
            <tr
              class:selected={selected.includes(row.address)}
              draggable="true"
              ondragstart={(e) => dragStart(e, row.address)}
              onclick={(e) => select(e, i)}
              oncontextmenu={(e) => openMenu(e, row.address)}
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
        <div class="empty">{attached ? 'Results appear here after the first scan.' : 'No game selected.'}</div>
      {:else if count === 0}
        <div class="empty">Nothing matched.</div>
      {/if}
    </div>
    <div class="foot">
      <button disabled={!selected.length} onclick={() => add(selected)}><Icon name="plus" />Add to saved</button>
      {#if selected.length > 1}<span class="dim">{selected.length} selected</span>{/if}
      <span class="spacer"></span>
      <span class="total dim">Found: {count === null ? '–' : count.toLocaleString()}</span>
      {#if pages > 1}
        <button disabled={page === 0} onclick={() => turn(-1)} aria-label="Previous page"><Icon name="left" /></button>
        <span class="dim">{page + 1} / {pages.toLocaleString()}</span>
        <button disabled={page >= pages - 1} onclick={() => turn(1)} aria-label="Next page"><Icon name="right" /></button>
      {/if}
    </div>
  </section>
</div>

{#if menu}<ContextMenu {menu} onclose={() => (menu = null)} />{/if}

<style>
  .trail-area { grid-area: trail; display: grid; min-height: 0; min-width: 0; }
  .scanner { grid-area: main; display: flex; flex-direction: column; gap: 8px; min-height: 0; min-width: 0; padding: 14px 14px 6px; }
  .controls { flex: none; display: grid; gap: 8px; min-width: 0; }
  .bar { display: flex; flex-wrap: wrap; align-items: stretch; gap: 8px; }
  .value { flex: 1 1 110px; font-size: 15px; }
  .bar select.kind { flex: 0 1 150px; }
  .go { min-width: 108px; }
  .reset { margin-left: auto; border-color: var(--line); color: var(--dim); }
  p { margin: 0; }
  .next { min-height: 20px; color: var(--text); }
  .tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--line); }
  .tabs button { border: 0; border-bottom: 3px solid transparent; border-radius: 0; padding: 5px 10px; color: var(--dim); font-weight: 600; }
  .tabs button:hover:not(:disabled) { background: transparent; color: var(--text); }
  .tabs button[aria-selected='true'] { color: var(--text); border-bottom-color: var(--course); }
  .running { width: 8px; height: 8px; border-radius: 50%; background: var(--live); animation: pulse 1.2s ease-in-out infinite; }
  @keyframes pulse { 50% { opacity: 0.3; } }
  .pane { min-height: 68px; }
  .line { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 14px; }
  fieldset { border: 0; padding: 0; margin: 0; min-width: 0; }
  fieldset:disabled label { opacity: 0.5; }
  .range { width: 82px; }
  .clean { display: grid; gap: 8px; }
  .hotkey { display: flex; align-items: center; gap: 6px; }
  .results { flex: 1; }
  .foot { display: flex; align-items: center; gap: 8px; padding-top: 8px; min-height: 40px; }
  .progress { display: flex; align-items: center; gap: 10px; }
  progress { flex: 1; height: 8px; appearance: none; border: 0; background: var(--deep); }
  progress::-webkit-progress-bar { background: var(--deep); }
  progress::-webkit-progress-value { background: var(--course); }
  .results { min-height: 110px; }
  @media (max-height: 720px) {
    .scanner { gap: 6px; padding-top: 8px; }
    .controls { gap: 5px; }
    .pane { min-height: 0; }
  }
</style>
