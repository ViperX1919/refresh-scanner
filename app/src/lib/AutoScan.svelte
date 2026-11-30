<script lang="ts">
  import type { AutoEvent, Direction } from './api';
  import Icon from './Icon.svelte';
  import KeyButton from './KeyButton.svelte';
  import { keyLabel, PRESETS, saveSettings, settings, type Key } from './keys.svelte';

  let {
    running,
    event,
    direction,
    disabled,
    onstart,
    onstop,
  }: {
    running: boolean;
    event: AutoEvent | null;
    direction: Direction;
    disabled: boolean;
    onstart: () => void;
    onstop: () => void;
  } = $props();

  const keys = $derived(settings.auto[settings.preset]);

  function set(which: 'up' | 'down', key: Key | null) {
    settings.auto[settings.preset][which] = key;
    saveSettings();
  }

  /** What the keys are doing right now. */
  const live = $derived(
    {
      idle: 'Standing still',
      up: 'Going up',
      down: 'Going down',
      paused: 'Paused: switch to the game',
    }[direction],
  );

  /** What the last finished pass did. */
  const last = $derived.by(() => {
    if (!event) return 'No pass finished yet.';
    const what = {
      waiting: 'Waiting',
      refreshed: 'Re-read values',
      narrowed: `Kept ${event.filter}`,
      interrupted: 'Keys changed, pass skipped',
      nothing: 'Nothing matched, list kept',
      stopped: 'Stopped',
    }[event.state];
    return `${what}. ${event.count.toLocaleString()} left.`;
  });
</script>

<div class="auto">
  <div class="line">
    {#if running}
      <button class="primary" onclick={onstop}><Icon name="stop" filled />Stop auto scan</button>
    {:else}
      <button class="primary" disabled={disabled || !keys.up || !keys.down} onclick={onstart}>
        <Icon name="play" filled />Start auto scan
      </button>
    {/if}
    <select aria-label="Looking for" bind:value={settings.preset} onchange={saveSettings} disabled={running}>
      {#each PRESETS as p (p.id)}<option value={p.id}>{p.label}</option>{/each}
    </select>
    <span class="pair" title="Key that lowers the value">
      <Icon name="decreased" />
      <KeyButton label="Key that lowers the value" value={keys.down} disabled={running} onchange={(k) => set('down', k)} />
    </span>
    <span class="pair" title="Key that raises the value">
      <Icon name="increased" />
      <KeyButton label="Key that raises the value" value={keys.up} disabled={running} onchange={(k) => set('up', k)} />
    </span>
    <label class="check">
      <input type="checkbox" bind:checked={settings.walk} onchange={saveSettings} disabled={running} />
      Walk for me
    </label>
  </div>
  {#if running}
    <p><span class="live" aria-live="polite">{live}</span> · {last}</p>
  {:else if settings.walk}
    <p>Stand in open space, press Start, click into the game and leave the keyboard alone.</p>
  {:else}
    <p>
      Hold {keyLabel(keys.down)} or {keyLabel(keys.up)} (arrows count too), then let go. Don't walk into walls.
    </p>
  {/if}
</div>

<style>
  .auto { display: grid; gap: 7px; }
  .line { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 14px; }
  .pair { display: flex; align-items: center; gap: 6px; }
  .pair :global(button) { min-width: 44px; }
  .live { color: var(--live); font-weight: 600; }
  p { margin: 0; color: var(--dim); }
  /* In a short window the results matter more than the instructions. */
  @media (max-height: 720px) {
    p:not(:has(.live)) { display: none; }
  }
</style>
