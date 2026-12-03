<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type ProcessInfo } from './api';
  import Icon from './Icon.svelte';
  import { attempt } from './toast.svelte';

  let { onpick, onclose }: { onpick: (pid: number) => void; onclose: () => void } = $props();

  let processes = $state<ProcessInfo[]>([]);
  let search = $state('');
  let windowedOnly = $state(true);

  // Searching always looks through every process.
  const shown = $derived(
    processes.filter(
      (p) =>
        (!windowedOnly || p.title !== null || search !== '') &&
        `${p.name} ${p.title ?? ''} ${p.pid}`.toLowerCase().includes(search.toLowerCase()),
    ),
  );

  /** The biggest of the programs sharing a name; a virtual machine holding a game is. */
  const largest = $derived.by(() => {
    const best = new Map<string, number>();
    const count = new Map<string, number>();
    for (const p of processes) {
      count.set(p.name, (count.get(p.name) ?? 0) + 1);
      if (p.memory > (best.get(p.name) ?? 0)) best.set(p.name, p.memory);
    }
    return (p: ProcessInfo) => (count.get(p.name) ?? 0) > 1 && p.memory > 0 && p.memory === best.get(p.name);
  });

  function size(bytes: number) {
    if (!bytes) return '';
    return bytes >= 1 << 30 ? `${(bytes / 2 ** 30).toFixed(1)} GB` : `${Math.round(bytes / 2 ** 20)} MB`;
  }

  const load = () => attempt(async () => (processes = await api.listProcesses()));
  onMount(() => void load());

  const focus = (node: HTMLInputElement) => node.focus();
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="panel dialog" role="dialog" aria-label="Select process">
    <div class="panel-head">
      <h2>Select process</h2>
      <span class="spacer"></span>
      <button class="ghost" onclick={onclose} aria-label="Close"><Icon name="close" /></button>
    </div>
    <div class="tools">
      <input
        use:focus
        aria-label="Search"
        placeholder="Search name, window title or PID"
        bind:value={search}
        onkeydown={(e) => e.key === 'Enter' && shown.length && onpick(shown[0].pid)}
      />
      <button onclick={load}>Refresh</button>
    </div>
    <label class="check"><input type="checkbox" bind:checked={windowedOnly} /> Only programs with a window</label>
    <div class="table-wrap">
      <table>
        <thead><tr><th style="width: 32%">Process</th><th style="width: 12%">PID</th><th style="width: 16%">Memory</th><th>Window</th></tr></thead>
        <tbody>
          {#each shown as p (p.pid)}
            <tr onclick={() => onpick(p.pid)}>
              <td>{p.name}</td>
              <td class="mono dim">{p.pid}</td>
              <td class="mono dim" title="Memory in use">
                {size(p.memory)}
                {#if largest(p)}<span class="big" title="The biggest process of this name. A game running in an emulator is usually in this one.">largest</span>{/if}
              </td>
              <td class="dim">{p.title ?? ''}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </div>
</div>

<style>
  .dialog { width: min(620px, 92vw); height: min(520px, 86vh); padding: 12px 14px 14px; }
  .tools { display: flex; gap: 8px; padding-bottom: 8px; }
  .tools input { flex: 1; }
  .check { padding-bottom: 8px; color: var(--dim); }
  tbody tr { cursor: pointer; }
  .big { margin-left: 4px; padding: 0 5px; border-radius: 8px; background: var(--live); color: var(--on-live); font-size: 11px; }
</style>
