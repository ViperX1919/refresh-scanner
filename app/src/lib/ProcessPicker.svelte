<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type ProcessInfo } from './api';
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

  const load = () => attempt(async () => (processes = await api.listProcesses()));
  onMount(() => void load());

  const focus = (node: HTMLInputElement) => node.focus();
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && onclose()} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && onclose()}>
  <div class="panel dialog" role="dialog" aria-label="Select process">
    <div class="panel-head">
      Select process
      <span class="spacer"></span>
      <button class="ghost" onclick={onclose} aria-label="Close">✕</button>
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
        <thead><tr><th style="width: 38%">Process</th><th style="width: 14%">PID</th><th>Window</th></tr></thead>
        <tbody>
          {#each shown as p (p.pid)}
            <tr onclick={() => onpick(p.pid)}>
              <td>{p.name}</td>
              <td class="mono dim">{p.pid}</td>
              <td class="dim">{p.title ?? ''}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  </div>
</div>

<style>
  .backdrop { position: fixed; inset: 0; background: #000a; display: grid; place-items: center; z-index: 10; }
  .dialog { width: min(620px, 92vw); height: min(520px, 86vh); padding-bottom: 8px; }
  .tools { display: flex; gap: 8px; padding: 0 8px 8px; }
  .tools input { flex: 1; }
  .check { display: flex; gap: 6px; align-items: center; padding: 0 10px 8px; color: var(--dim); }
  tbody tr { cursor: pointer; }
</style>
