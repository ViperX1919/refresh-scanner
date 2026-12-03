<script lang="ts">
  import { listen } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import {
    api,
    type BindState,
    type FindEvent,
    type FlyState,
    type ListRow,
    type PointerJob,
    type PointerRunning,
    type Status,
  } from './lib/api';
  import Contours from './lib/Contours.svelte';
  import FlyMode from './lib/FlyMode.svelte';
  import Icon from './lib/Icon.svelte';
  import Inspect from './lib/Inspect.svelte';
  import Keybinds from './lib/Keybinds.svelte';
  import PointerFinder from './lib/PointerFinder.svelte';
  import { attempt, toast } from './lib/toast.svelte';
  import ProcessPicker from './lib/ProcessPicker.svelte';
  import Scanner from './lib/Scanner.svelte';
  import SavedList from './lib/SavedList.svelte';

  let status = $state<Status | null>(null);
  let entries = $state<ListRow[]>([]);
  let picking = $state(false);
  let scanner = $state<Scanner>();

  let selected = $state<number[]>([]);
  /** The entry whose watcher or memory view is open. */
  let inspecting = $state<{ id: number; tab: 'writes' | 'memory' } | null>(null);
  const inspected = $derived(entries.find((e) => e.id === inspecting?.id));
  let binding = $state(false);
  let binds = $state<BindState>({ groups: [], on: [] });
  const active = $derived(binds.groups.filter((g) => binds.on.includes(g.id)));

  /** The key names bound to each saved entry. */
  const boundKeys = $derived.by(() => {
    const keys: Record<number, string[]> = {};
    for (const bind of binds.groups.flatMap((g) => g.binds)) {
      for (const id of bind.targets) {
        if (bind.key && !keys[id]?.includes(bind.key.label)) (keys[id] ??= []).push(bind.key.label);
      }
    }
    return keys;
  });

  const refreshBinds = () => attempt(async () => (binds = await api.getBinds()));

  const turnBind = (id: number, on: boolean) => attempt(async () => (binds.on = await api.setBindOn(id, on)));

  let flySetup = $state(false);
  let fly = $state<FlyState | null>(null);

  const refreshFly = () => attempt(async () => (fly = await api.getFly()));
  /** The latest word from Auto find. */
  let autoFind = $state<FindEvent | null>(null);
  /** Bumped to show the Fly screen the settings Auto find has just saved. */
  let flyShown = $state(0);

  async function startFind() {
    autoFind = { message: 'Starting…', done: false, saved: false };
    if (!(await attempt(() => api.autoFindStart()))) autoFind = null;
  }
  const turnFly = (on: boolean) =>
    attempt(async () => {
      const now = await api.setFlyOn(on);
      if (fly) fly.on = now;
    });

  onMount(() => {
    // A toggle key was pressed in the game.
    const offBinds = listen<number[]>('binds-on', (e) => (binds.on = e.payload));
    const offFly = listen<boolean>('fly-on', (e) => fly && (fly.on = e.payload));
    const offFind = listen<FindEvent>('autofind', async (e) => {
      if (e.payload.saved) {
        await attempt(refreshList);
        await refreshFly();
        flyShown += 1;
      }
      autoFind = e.payload;
    });
    return () => {
      void offBinds.then((stop) => stop());
      void offFly.then((stop) => stop());
      void offFind.then((stop) => stop());
    };
  });

  let jobs = $state<PointerJob[]>([]);
  let running = $state<PointerRunning | null>(null);
  /** The entry whose pointer finder is open. */
  let finding = $state<number | null>(null);
  const found = $derived(entries.find((e) => e.id === finding));
  /** Searches that still need a restart or a check. */
  const unfinished = $derived(jobs.filter((j) => j.restarts < 2));

  async function refreshList() {
    entries = await api.listEntries();
    jobs = await api.pointerJobs();
  }

  async function search(id: number) {
    // Shown at once; the poll takes over from here.
    running = { id, phase: '', fraction: 0 };
    await attempt(() => api.pointerStart(id));
    running = await api.pointerRunning();
    await attempt(refreshList);
  }

  /** Opens the finder, starting a search if this entry has none. */
  async function findPointer(id: number) {
    await attempt(async () => {
      await refreshList();
      finding = id;
      if (!jobs.some((j) => j.id === id) && !running) void search(id);
    });
  }

  async function addAndFind(address: string) {
    await attempt(async () => {
      const [id] = await api.listAdd([address]);
      await findPointer(id);
    });
  }

  async function confirmPointer(id: number, address: string) {
    await attempt(async () => {
      await api.pointerConfirm(id, address);
      await findPointer(id);
    });
  }

  async function attach(pid: number) {
    const before = status?.name;
    const ok = await attempt(async () => {
      status = await api.attach(pid);
      if (status.name !== before) finding = null;
      autoFind = null;
      scanner?.reset();
      selected = [];
      await refreshList();
      await refreshBinds();
      await refreshFly();
    });
    if (ok) picking = false;
  }

  /** After the game restarts, attach to the new copy of the same program. */
  async function reconnect(name: string) {
    // Windowed processes are listed first, which picks the game over its helpers.
    const next = (await api.listProcesses()).find((p) => p.name === name);
    // The picker may have been opened, or another program chosen, meanwhile.
    if (next && !picking && status?.name === name && !status.alive) await attach(next.pid);
  }

  onMount(() => {
    let stopped = false;
    let tried = 0;
    // One poll at a time, so a slow reply never piles up requests.
    async function poll() {
      try {
        status = await api.status();
        if (status) {
          running = await api.pointerRunning();
          await refreshList();
          await scanner?.refresh();
          // A game that was restarted is picked up without being asked.
          if (!status.alive && !picking && Date.now() - tried > 2000) {
            tried = Date.now();
            await reconnect(status.name);
          }
        }
      } catch (error) {
        console.error(error);
      }
      if (!stopped) setTimeout(poll, 500);
    }
    poll();
    return () => (stopped = true);
  });
</script>

<Contours />
<div class="app">
  <header>
    <strong class="brand">Refresh</strong>
    <button class:primary={!status} onclick={() => (picking = true)}>
      {status ? 'Change process' : 'Select process'}
    </button>
    {#if status}
      <span class="process">
        <span class="dot" class:dead={!status.alive}></span>
        {status.name}
      </span>
      <span class="dim pid">PID {status.pid} · {status.pointerSize * 8}-bit</span>
      {#if !status.alive}
        <span class="changed">closed</span>
        <span class="dim">waiting for it to start again…</span>
      {/if}
    {:else}
      <span class="dim">No process selected</span>
    {/if}
    <span class="spacer"></span>
    {#if running && finding === null}
      <button onclick={() => (finding = running!.id)}>
        <Icon name="pointer" />Searching {Math.round(running.fraction * 100)}%
      </button>
    {:else if unfinished.length && finding === null && status?.alive}
      {@const job = unfinished.find((j) => j.newRun) ?? unfinished[0]}
      <button class="job" class:primary={job.newRun} onclick={() => (finding = job.id)}>
        <Icon name="pointer" /><span>{job.newRun ? 'Check pointer' : 'Pointer'}: {job.name}</span>
      </button>
    {/if}
    {#each active as group (group.id)}
      <button class="live" title="On. Click to switch off." onclick={() => turnBind(group.id, false)}>
        {group.name || 'Keys'} on{group.toggle ? ` · ${group.toggle.label}` : ''}
      </button>
    {/each}
    {#if fly?.on}
      <button class="live" title="Flying. Click to switch off." onclick={() => turnFly(false)}>
        Flying{fly.fly.toggle ? ` · ${fly.fly.toggle.label}` : ''}
      </button>
    {/if}
    <button disabled={!status} onclick={() => (flySetup = true)}><Icon name="fly" />Fly</button>
    <button disabled={!status} onclick={() => (binding = true)}><Icon name="keys" />Keybinds</button>
  </header>

  <Scanner
    bind:this={scanner}
    attached={!!status?.alive}
    onadded={refreshList}
    {jobs}
    onpointer={addAndFind}
    onconfirm={confirmPointer}
  />
  <div class="saved">
    <SavedList
      bind:selected
      {entries}
      {boundKeys}
      {jobs}
      onpointer={findPointer}
      oninspect={(id, tab) => (inspecting = { id, tab })}
      attached={!!status?.alive}
      onchanged={refreshList}
      onbind={() => (binding = true)}
    />
  </div>
</div>

{#if binding}
  <Keybinds
    {entries}
    targets={selected.filter((id) => entries.some((e) => e.id === id))}
    on={binds.on}
    onturn={turnBind}
    onsaved={refreshBinds}
    onclose={() => (binding = false)}
  />
{/if}

{#if flySetup && fly}
  {#key flyShown}
    <FlyMode
      {entries}
      initial={fly.fly}
      on={fly.on}
      {autoFind}
      onfind={startFind}
      onturn={turnFly}
      onsaved={(state) => (fly = state)}
      onclose={() => (flySetup = false)}
    />
  {/key}
{/if}

{#if found}
  {#key found.id}
    <PointerFinder
      entry={found}
      job={jobs.find((j) => j.id === found.id)}
      {running}
      alive={!!status?.alive}
      onsearch={() => search(found.id)}
      onchanged={refreshList}
      onshow={() => {
        selected = [found.id];
        finding = null;
      }}
      onadded={async (ids) => {
        await refreshList();
        selected = ids;
        finding = null;
      }}
      onclose={() => (finding = null)}
    />
  {/key}
{/if}

{#if inspecting && inspected?.address}
  <!-- Keyed by id, so the address it watches is the one it was opened on. -->
  {#key inspecting.id}
    <Inspect
      address={inspected.address}
      name={inspected.name}
      valueType={inspected.valueType}
      tab={inspecting.tab}
      onadded={refreshList}
      onclose={() => (inspecting = null)}
    />
  {/key}
{/if}

{#if picking}
  <ProcessPicker onpick={attach} onclose={() => (picking = false)} />
{/if}

{#if toast.message}
  <button class="toast" aria-live="assertive" onclick={() => (toast.message = '')}>{toast.message}</button>
{/if}

<style>
  /* Narrow: saved values sit under the results. Wide: they get their own column. */
  .app {
    display: grid;
    grid-template-columns: 164px minmax(0, 1fr);
    grid-template-rows: 54px minmax(0, 3fr) minmax(0, 2fr);
    grid-template-areas: 'head head' 'trail main' 'trail saved';
    height: 100%;
  }
  header {
    grid-area: head;
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 0 14px;
    min-width: 0;
    white-space: nowrap;
    background: var(--deep);
    border-bottom: 2px solid var(--course);
  }
  .brand { font-size: 22px; font-weight: 700; margin-right: 6px; }
  .process { display: flex; align-items: center; gap: 7px; overflow: hidden; text-overflow: ellipsis; }
  .dot { width: 9px; height: 9px; border-radius: 50%; background: var(--good); }
  .dot.dead { background: var(--bad); }
  .live { background: var(--live); border-color: var(--live); color: var(--on-live); font-weight: 600; }
  .live:hover:not(:disabled) { background: var(--live); border-color: var(--text); }
  .job { min-width: 0; flex-shrink: 1; }
  .job span { overflow: hidden; text-overflow: ellipsis; }
  /* Room for the header buttons comes from the process number first. */
  @media (max-width: 899px) {
    .pid { display: none; }
  }
  .saved { grid-area: saved; display: flex; flex-direction: column; min-height: 0; min-width: 0; padding: 4px 14px 14px; }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 18px;
    transform: translateX(-50%);
    max-width: 90%;
    white-space: normal;
    background: var(--deep);
    border-color: var(--bad);
    box-shadow: 0 8px 26px #0009;
    z-index: 20;
  }
  .toast:hover:not(:disabled) { background: var(--deep); }

  @media (max-width: 1179px) and (max-height: 720px) {
    .app { grid-template-rows: 54px minmax(0, 2fr) minmax(0, 1fr); }
  }

  @media (min-width: 1180px) {
    .app {
      grid-template-columns: 210px minmax(0, 1fr) minmax(400px, 34%);
      grid-template-rows: 54px minmax(0, 1fr);
      grid-template-areas: 'head head head' 'trail main saved';
    }
    .saved { padding: 14px 14px 14px 0; }
  }
</style>
