<script lang="ts">
  import type { AutoEvent } from './api';
  import KeyButton from './KeyButton.svelte';
  import { keyLabel, PRESETS, saveSettings, settings, type Key } from './keys.svelte';

  let {
    running,
    event,
    disabled,
    onstart,
    onstop,
  }: {
    running: boolean;
    event: AutoEvent | null;
    disabled: boolean;
    onstart: () => void;
    onstop: () => void;
  } = $props();

  const keys = $derived(settings.auto[settings.preset]);

  function set(which: 'up' | 'down', key: Key | null) {
    settings.auto[settings.preset][which] = key;
    saveSettings();
  }

  const message = $derived.by(() => {
    if (!running) {
      return `Hold ${keyLabel(keys.down)} for decreased, ${keyLabel(keys.up)} for increased, let go for unchanged.`;
    }
    if (!event) return 'Switch to the game.';
    if (event.direction === 'paused') return 'Paused: switch to the game.';
    const moving = { idle: 'Standing still', up: 'Going up', down: 'Going down' }[event.direction];
    const what = {
      waiting: 'waiting',
      refreshed: 're-read values',
      narrowed: 'narrowed',
      interrupted: 'keys changed, pass skipped',
      nothing: 'nothing matched, list kept',
      stopped: 'stopped',
    }[event.state];
    return `${moving}: ${what}. ${event.count.toLocaleString()} left.`;
  });
</script>

<div class="auto">
  <label class="field">
    <span>Looking for</span>
    <select bind:value={settings.preset} onchange={saveSettings} disabled={running}>
      {#each PRESETS as p (p.id)}<option value={p.id}>{p.label}</option>{/each}
    </select>
  </label>
  <div class="keys">
    <span>Value down</span>
    <KeyButton label="Key that lowers the value" value={keys.down} disabled={running} onchange={(k) => set('down', k)} />
    <span>Value up</span>
    <KeyButton label="Key that raises the value" value={keys.up} disabled={running} onchange={(k) => set('up', k)} />
  </div>
  {#if running}
    <button onclick={onstop}>■ Stop auto scan</button>
  {:else}
    <button disabled={disabled || !keys.up || !keys.down} onclick={onstart}>▶ Start auto scan</button>
  {/if}
  <p aria-live="polite">{message}</p>
  {#if !running}
    <p>Don't walk into walls: a held key must really move the value.</p>
  {/if}
</div>

<style>
  .auto { display: grid; gap: 8px; }
  .field { display: grid; grid-template-columns: 80px 1fr; align-items: center; gap: 8px; color: var(--dim); }
  .field select { color: var(--text); }
  .keys { display: grid; grid-template-columns: auto 1fr auto 1fr; align-items: center; gap: 6px; color: var(--dim); }
  .keys :global(button) { color: var(--text); }
  p { margin: 0; color: var(--dim); font-size: 12px; }
</style>
