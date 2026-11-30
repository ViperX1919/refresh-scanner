<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type ListRow, type Status } from './lib/api';
  import { attempt, toast } from './lib/toast.svelte';
  import ProcessPicker from './lib/ProcessPicker.svelte';
  import Scanner from './lib/Scanner.svelte';
  import SavedList from './lib/SavedList.svelte';

  let status = $state<Status | null>(null);
  let entries = $state<ListRow[]>([]);
  let picking = $state(false);
  let scanner = $state<Scanner>();

  async function refreshList() {
    entries = await api.listEntries();
  }

  async function attach(pid: number) {
    const ok = await attempt(async () => {
      status = await api.attach(pid);
      scanner?.reset();
      await refreshList();
    });
    if (ok) picking = false;
  }

  /** After the game restarts, attach to the new copy of the same program. */
  async function reconnect() {
    const name = status?.name;
    await attempt(async () => {
      const found = (await api.listProcesses()).find((p) => p.name === name);
      if (!found) throw `${name} is not running yet`;
      await attach(found.pid);
    });
  }

  onMount(() => {
    let stopped = false;
    // One poll at a time, so a slow reply never piles up requests.
    async function poll() {
      try {
        status = await api.status();
        if (status) {
          await refreshList();
          await scanner?.refresh();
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

<div class="app">
  <header>
    <strong class="brand">Refresh</strong>
    <button class:primary={!status} onclick={() => (picking = true)}>
      {status ? 'Change process' : 'Select process'}
    </button>
    {#if status}
      <span class="dot" class:dead={!status.alive}></span>
      <span>{status.name}</span>
      <span class="dim">PID {status.pid} · {status.pointerSize * 8}-bit</span>
      {#if !status.alive}
        <span class="changed">closed</span>
        <button onclick={reconnect}>Reconnect</button>
      {/if}
    {:else}
      <span class="dim">No process selected</span>
    {/if}
  </header>

  <Scanner bind:this={scanner} attached={!!status?.alive} onadded={refreshList} />
  <SavedList {entries} attached={!!status?.alive} onchanged={refreshList} />
</div>

{#if picking}
  <ProcessPicker onpick={attach} onclose={() => (picking = false)} />
{/if}

{#if toast.message}
  <button class="toast" onclick={() => (toast.message = '')}>{toast.message}</button>
{/if}

<style>
  .app {
    display: grid;
    grid-template-rows: auto minmax(0, 3fr) minmax(0, 2fr);
    gap: 8px;
    height: 100%;
    padding: 8px;
  }
  header { display: flex; align-items: center; gap: 10px; min-height: 30px; }
  .brand { color: var(--accent); font-size: 15px; margin-right: 4px; }
  .dot { width: 8px; height: 8px; border-radius: 50%; background: var(--good); }
  .dot.dead { background: var(--bad); }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 16px;
    transform: translateX(-50%);
    max-width: 90%;
    white-space: normal;
    border-color: var(--bad);
    z-index: 20;
  }
</style>
