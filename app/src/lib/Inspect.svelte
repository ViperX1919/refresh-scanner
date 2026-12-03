<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { api, type ValueType, type WatchState } from './api';
  import Icon from './Icon.svelte';
  import { attempt, showNote } from './toast.svelte';

  let {
    address,
    name,
    valueType,
    tab: first,
    onadded,
    onclose,
  }: {
    /** Hex, as the saved list shows it. */
    address: string;
    name: string;
    valueType: ValueType;
    tab: 'writes' | 'memory';
    onadded: () => Promise<void>;
    onclose: () => void;
  } = $props();

  type Tab = 'writes' | 'memory';
  // svelte-ignore state_referenced_locally
  let tab = $state<Tab>(first);

  const SIZES: Partial<Record<ValueType, number>> = { i8: 1, i16: 2, i32: 4, i64: 8, f32: 4, f64: 8 };
  // svelte-ignore state_referenced_locally
  const target = parseInt(address, 16);
  // svelte-ignore state_referenced_locally
  const size = SIZES[valueType] ?? 8;
  const hex = (n: number, width = 0) => n.toString(16).toUpperCase().padStart(width, '0');

  /** Pressed Escape: leaves the dialog. */
  function keys(event: KeyboardEvent) {
    if (event.key === 'Escape') onclose();
  }

  // ---- Memory ----
  const ROWS = 24;
  const WIDTH = 16;
  const COUNT = ROWS * WIDTH;
  let start = $state(Math.max(0, target - (target % WIDTH) - 8 * WIDTH));
  let bytes = $state<number[]>([]);
  let readable = $state<boolean[]>([]);
  /** Byte index to when it last changed. */
  let changed = $state<Record<number, number>>({});
  let now = $state(Date.now());
  let chosen = $state(target);
  let jump = $state('');
  let problem = $state('');
  let shownAt = -1;
  let loading = false;

  async function load() {
    if (loading) return;
    loading = true;
    const at = start;
    try {
      const dump = await api.memoryView(hex(at), COUNT);
      if (at !== start) return;
      if (shownAt === at && bytes.length === COUNT) {
        for (let i = 0; i < COUNT; i++) {
          if (dump.readable[i] && readable[i] && dump.bytes[i] !== bytes[i]) changed[i] = Date.now();
        }
      } else {
        changed = {};
      }
      bytes = dump.bytes;
      readable = dump.readable;
      shownAt = at;
      problem = '';
    } catch (error) {
      problem = String(error);
      bytes = [];
      readable = [];
    } finally {
      loading = false;
    }
  }

  function go(to: number, select = to) {
    start = Math.max(0, to - (to % WIDTH) - 8 * WIDTH);
    chosen = select;
    shownAt = -1;
    void load();
  }

  function goTyped() {
    const value = parseInt(jump.trim().replace(/^0x/i, ''), 16);
    if (Number.isNaN(value)) return showNote('That is not an address');
    go(value);
  }

  function wheel(event: WheelEvent) {
    event.preventDefault();
    start = Math.max(0, start + (event.deltaY > 0 ? 1 : -1) * 4 * WIDTH);
    shownAt = -1;
    void load();
  }

  const hot = (i: number) => now - (changed[i] ?? 0) < 3000;
  const ascii = (b: number) => (b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : '.');

  /** What the bytes at the chosen address read as. */
  const reading = $derived.by(() => {
    const at = chosen - start;
    if (at < 0 || at >= COUNT || !readable[at]) return null;
    const raw = new Uint8Array(8);
    for (let i = 0; i < 8 && at + i < COUNT; i++) raw[i] = bytes[at + i] ?? 0;
    const view = new DataView(raw.buffer);
    const float = (n: number) => (Number.isFinite(n) ? String(Math.round(n * 1e6) / 1e6) : String(n));
    const pointer = view.getBigUint64(0, true);
    return {
      rows: [
        { type: 'i8' as ValueType, label: '1 byte', text: String(view.getInt8(0)) },
        { type: 'i16' as ValueType, label: '2 bytes', text: String(view.getInt16(0, true)) },
        { type: 'i32' as ValueType, label: '4 bytes', text: String(view.getInt32(0, true)) },
        { type: 'i64' as ValueType, label: '8 bytes', text: String(view.getBigInt64(0, true)) },
        { type: 'f32' as ValueType, label: 'Float', text: float(view.getFloat32(0, true)) },
        { type: 'f64' as ValueType, label: 'Double', text: float(view.getFloat64(0, true)) },
      ],
      pointer,
      // Plausible as an address in a 64-bit program.
      likely: pointer > 0x10000n && pointer < 0x8000_0000_0000n,
    };
  });

  async function saveAs(type: ValueType) {
    const ok = await attempt(async () => {
      await api.listAddManual(hex(chosen), name ? `${name} (nearby)` : '', type, 16);
      await onadded();
    });
    if (ok) showNote(`Added ${hex(chosen)} to the saved list`);
  }

  // ---- Writes ----
  let access = $state(false);
  let watch = $state<WatchState | null>(null);
  let starting = $state(false);

  async function begin() {
    starting = true;
    await attempt(() => api.watchStart(address, size, access));
    starting = false;
    await poll();
  }

  async function end() {
    await attempt(api.watchStop);
    await poll();
  }

  async function poll() {
    try {
      watch = await api.watchState();
    } catch (error) {
      console.error(error);
    }
  }

  function openObject(value: string, offset: number) {
    tab = 'memory';
    go(parseInt(value, 16), parseInt(value, 16) + offset);
  }

  const place = (hit: { place: string | null; address: string }) => hit.place ?? hit.address;

  onMount(() => {
    void load();
    void poll();
    const timer = setInterval(() => {
      now = Date.now();
      if (tab === 'memory') void load();
      else void poll();
    }, 500);
    return () => clearInterval(timer);
  });

  // The program runs slower while watched, so stopping is not left to chance.
  onDestroy(() => void api.watchStop().catch(() => {}));
</script>

<svelte:window onkeydown={keys} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="panel dialog" role="dialog" aria-label="Inspect {name || address}">
    <div class="panel-head">
      <h2>{name || 'Address'} <span class="mono dim">{address}</span></h2>
      <span class="spacer"></span>
      <button class="ghost" onclick={onclose} aria-label="Close"><Icon name="close" /></button>
    </div>
    <div class="tabs">
      <button class:primary={tab === 'writes'} onclick={() => (tab = 'writes')}>What writes this</button>
      <button class:primary={tab === 'memory'} onclick={() => (tab = 'memory')}>Memory around it</button>
    </div>

    {#if tab === 'writes'}
      <div class="body">
        <p class="dim">
          Finds the part of the game's code that changes this value. Start watching, then do something in the game that
          changes it (take damage, spend a coin). The code that did it shows up below.
        </p>
        <div class="bar">
          {#if watch?.running}
            <button class="primary" onclick={end}><Icon name="stop" filled />Stop watching</button>
            <span class="live-note">Watching {size} {size === 1 ? 'byte' : 'bytes'} · {watch.total.toLocaleString()} {watch.total === 1 ? 'hit' : 'hits'}</span>
          {:else}
            <button class="primary" disabled={starting} onclick={begin}><Icon name="play" filled />{starting ? 'Starting…' : 'Start watching'}</button>
            <label class="check"><input type="radio" bind:group={access} value={false} /> Only writes</label>
            <label class="check"><input type="radio" bind:group={access} value={true} /> Reads too</label>
          {/if}
        </div>
        {#if watch?.error}<p class="problem">{watch.error}</p>{/if}
        {#if watch && !watch.running && !watch.error}
          <p class="problem">The watcher stopped, probably because the game closed.</p>
        {/if}

        <div class="table-wrap">
          <table>
            <thead><tr><th style="width: 9%">Hits</th><th>Code that did it</th><th style="width: 36%">Belongs to</th></tr></thead>
            <tbody>
              {#each watch?.hits ?? [] as hit (hit.address)}
                <tr>
                  <td>{hit.count.toLocaleString()}</td>
                  <td>
                    <div class="mono code">{hit.text}</div>
                    <div class="mono dim small" title={hit.address}>{place(hit)}</div>
                  </td>
                  <td>
                    {#if hit.base}
                      <div class="mono">{hit.base.register} = {hit.base.value}</div>
                      <div class="dim small">
                        value is {hit.base.offset >= 0 ? '+' : '−'}{hex(Math.abs(hit.base.offset))} into it
                        <button class="link" onclick={() => openObject(hit.base!.value, hit.base!.offset)}>look</button>
                      </div>
                    {:else if hit.fixed}
                      <span class="dim">A fixed place in the program</span>
                    {:else}
                      <span class="dim">Reached by an index</span>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
          {#if !watch?.hits.length}
            <div class="empty">
              {watch?.running ? 'Waiting. Change the value in the game.' : 'Nothing yet.'}
            </div>
          {/if}
        </div>
        <p class="dim small">
          Does not work for games inside an emulator or virtual machine (Google Play Games, BlueStacks), and some games
          close when they find a debugger attached. Watching ends when you close this window.
        </p>
      </div>
    {:else}
      <div class="body">
        <div class="bar">
          <button onclick={() => go(start + 8 * WIDTH - 0x100, chosen)} title="Earlier" aria-label="Earlier"><Icon name="left" /></button>
          <button onclick={() => go(start + 8 * WIDTH + 0x100, chosen)} title="Later" aria-label="Later"><Icon name="right" /></button>
          <button onclick={() => go(target)}>Back to value</button>
          <form class="jump" onsubmit={(e) => { e.preventDefault(); goTyped(); }}>
            <input class="mono" aria-label="Go to address" placeholder="Go to address" bind:value={jump} />
            <button type="submit">Go</button>
          </form>
        </div>
        {#if problem}
          <p class="problem">{problem}</p>
        {:else}
          <div class="grid mono" role="presentation" onwheel={wheel}>
            {#each Array(ROWS) as _, r}
              {@const row = start + r * WIDTH}
              <div class="line">
                <span class="at dim">{hex(row)}</span>
                <span class="cells">
                  {#each Array(WIDTH) as _, c}
                    {@const i = r * WIDTH + c}
                    {@const at = row + c}
                    <button
                      class="cell"
                      class:mine={at >= target && at < target + size}
                      class:chosen={at === chosen}
                      class:hot={hot(i)}
                      class:gap={!readable[i]}
                      onclick={() => (chosen = at)}
                    >{readable[i] ? hex(bytes[i] ?? 0, 2) : '??'}</button>
                  {/each}
                </span>
                <span class="text dim">{#each Array(WIDTH) as _, c}{readable[r * WIDTH + c] ? ascii(bytes[r * WIDTH + c]) : '?'}{/each}</span>
              </div>
            {/each}
          </div>
        {/if}
        {#if reading}
          <div class="reading">
            <strong class="mono">{hex(chosen)}</strong>
            {#each reading.rows as item (item.type)}
              <span class="item">
                <span class="dim">{item.label}</span>
                <span class="mono">{item.text}</span>
                <button class="link" title="Add this address to the saved list as {item.label}" onclick={() => saveAs(item.type)}>add</button>
              </span>
            {/each}
            <span class="item">
              <span class="dim">Pointer</span>
              <span class="mono">{reading.pointer.toString(16).toUpperCase()}</span>
              {#if reading.likely}
                <button class="link" onclick={() => go(Number(reading.pointer))}>follow</button>
              {/if}
            </span>
          </div>
        {/if}
        <p class="dim small">Yellow is the value itself; green bytes changed in the last few seconds. Scroll to move. Click a byte to read it as numbers.</p>
      </div>
    {/if}
  </div>
</div>

<style>
  .dialog { width: min(820px, 96vw); max-height: min(700px, 94vh); padding: 12px 16px 14px; }
  .tabs { display: flex; gap: 8px; padding-bottom: 10px; }
  .body { display: flex; flex-direction: column; min-height: 0; flex: 1; }
  p { margin: 0; padding-bottom: 10px; max-width: 74ch; }
  .small { font-size: 12px; }
  .bar { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; padding-bottom: 10px; }
  .live-note { color: var(--live); font-weight: 600; }
  .check { color: var(--dim); }
  .problem { color: var(--bad); }
  .table-wrap { flex: 1 1 200px; min-height: 150px; }
  td { vertical-align: top; padding-top: 6px; padding-bottom: 6px; }
  .code { font-size: 14px; }
  .link { background: none; border: none; padding: 0 4px; color: var(--course); text-decoration: underline; cursor: pointer; }
  .jump { display: flex; gap: 6px; margin-left: auto; }
  .jump input { width: 170px; }
  .grid { border: 1px solid var(--line); background: var(--panel); padding: 6px 8px; overflow: auto; flex: 1 1 auto; min-height: 0; }
  .line { display: flex; align-items: center; gap: 12px; white-space: nowrap; line-height: 1.55; }
  .at { width: 110px; flex: none; }
  .cells { display: flex; gap: 2px; }
  .cell { padding: 0 3px; min-width: 24px; background: none; border: 1px solid transparent; border-radius: 3px; color: inherit; font: inherit; cursor: pointer; }
  .cell:hover { border-color: var(--line); }
  .cell.mine { color: var(--live); font-weight: 700; }
  .cell.hot { background: color-mix(in srgb, var(--good) 35%, transparent); }
  .cell.gap { opacity: 0.35; }
  .cell.chosen { border-color: var(--text); }
  .text { letter-spacing: 1px; }
  .reading { display: flex; flex-wrap: wrap; align-items: baseline; gap: 4px 16px; padding: 8px 2px 4px; }
  .item { display: inline-flex; align-items: baseline; gap: 6px; }
</style>
