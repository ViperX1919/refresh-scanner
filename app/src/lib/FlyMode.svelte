<script lang="ts">
  import { untrack } from 'svelte';
  import { api, isNumber, type BoundKey, type FindEvent, type Fly, type FlyState, type ListRow } from './api';
  import Icon from './Icon.svelte';
  import KeyButton from './KeyButton.svelte';
  import { capture } from './keys.svelte';
  import { attempt } from './toast.svelte';

  let {
    entries,
    initial,
    on,
    autoFind,
    onfind,
    onturn,
    onsaved,
    onclose,
  }: {
    entries: ListRow[];
    initial: Fly;
    on: boolean;
    autoFind: FindEvent | null;
    onfind: () => void;
    onturn: (on: boolean) => void;
    onsaved: (state: FlyState) => void;
    onclose: () => void;
  } = $props();

  type Slot = 'x' | 'y' | 'z' | 'yaw' | 'pitch' | 'velocity';
  type KeySlot = 'forward' | 'back' | 'left' | 'right' | 'up' | 'down' | 'boost' | 'toggle';

  const SLOTS: { id: Slot; label: string; hint: string; guess: RegExp }[] = [
    { id: 'x', label: 'X', hint: 'Position, sideways', guess: /\bx\b/i },
    { id: 'y', label: 'Height (Y)', hint: 'Position, up and down', guess: /\b(y|height)\b/i },
    { id: 'z', label: 'Z', hint: 'Position, sideways', guess: /\bz\b/i },
    { id: 'yaw', label: 'Yaw', hint: 'Camera, left and right', guess: /\byaw\b/i },
    { id: 'pitch', label: 'Pitch', hint: 'Camera, up and down. Optional', guess: /\bpitch\b/i },
    { id: 'velocity', label: 'Velocity', hint: 'Held still to stop shaking. Optional', guess: /\bvelocity\b/i },
  ];
  const KEYS: { id: KeySlot; label: string }[] = [
    { id: 'toggle', label: 'On / off' },
    { id: 'forward', label: 'Forward' },
    { id: 'back', label: 'Back' },
    { id: 'left', label: 'Left' },
    { id: 'right', label: 'Right' },
    { id: 'up', label: 'Up' },
    { id: 'down', label: 'Down' },
    { id: 'boost', label: 'Faster' },
  ];

  const numbers = () => entries.filter((e) => isNumber(e.valueType));

  /** A copy to edit, with empty slots filled from entries named to match. */
  function starting(): Fly {
    const copy = $state.snapshot(initial) as Fly;
    for (const slot of SLOTS) copy[slot.id] ??= numbers().find((e) => slot.guess.test(e.name))?.id ?? null;
    return copy;
  }

  let fly = $state<Fly>(untrack(starting));
  let pending: Promise<unknown> = Promise.resolve();

  const ready = $derived([fly.x, fly.y, fly.z, fly.yaw].every((id) => entries.some((e) => e.id === id)));
  const repeated = $derived.by(() => {
    const chosen = SLOTS.map((s) => fly[s.id]).filter((id) => id !== null);
    return new Set(chosen).size < chosen.length;
  });
  const badSpeed = $derived(!fly.speed.trim() || !Number.isFinite(Number(fly.speed.replace(',', '.'))));

  const searching = $derived(!!autoFind && !autoFind.done);

  /** Saves in order, so a later change never loses to an earlier one. */
  function save() {
    // Auto find writes these settings itself; ours would overwrite them.
    if (searching) return pending;
    pending = pending.then(() => attempt(async () => onsaved(await api.setFly($state.snapshot(fly)))));
    return pending;
  }

  async function close() {
    await save();
    onclose();
  }

  async function turn() {
    await save();
    onturn(!on);
  }

  const row = (id: number | null) => entries.find((e) => e.id === id);
  const title = (e: ListRow) => `${e.name}${e.group ? ` (${e.group})` : ''}, …${(e.address ?? e.location).slice(-4)}`;
  const asKey = (key: BoundKey | null) => key && { ...key, ctrl: false, shift: false, alt: false };

  function escape(event: KeyboardEvent) {
    // A key button waiting for a key handles Escape itself.
    if (event.key === 'Escape' && !capture.active) close();
  }

  // Whatever was filled in by name is kept without needing a change.
  untrack(save);
</script>

<svelte:window onkeydown={escape} />

<div class="backdrop" role="presentation" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="panel dialog" role="dialog" aria-label="Fly">
    <div class="panel-head">
      <h2>Fly</h2>
      <span class="spacer"></span>
      <button class="ghost" onclick={close} aria-label="Close"><Icon name="close" /></button>
    </div>

    <div class="body">
      <p class="dim">
        Move in the direction you are looking. Choose your position and camera angle from the saved list, then press the
        on / off key in the game. While it is on, you are held in the air.
      </p>

      <div class="find" aria-label="Auto find">
        {#if searching}
          <button onclick={() => attempt(() => api.autoFindStop())}><Icon name="stop" />Stop</button>
        {:else}
          <button class="primary" onclick={onfind}><Icon name="play" />Auto find</button>
        {/if}
        <span class:dim={!autoFind} aria-live="polite">
          {autoFind?.message ?? 'Finds your position and camera angle by moving the mouse and walking for you.'}
        </span>
      </div>
      <p class="dim">
        For Auto find, stand on flat, open ground somewhere safe. Unity games usually need only the mouse. Click it, click into the game, then leave the mouse and
        keyboard alone. Escape stops it.
      </p>

      <section aria-label="Values">
        {#each SLOTS as slot (slot.id)}
          <label for="fly-{slot.id}">{slot.label}</label>
          <select
            id="fly-{slot.id}"
            aria-label={slot.label}
            value={row(fly[slot.id]) ? String(fly[slot.id]) : ''}
            onchange={(e) => {
              fly[slot.id] = e.currentTarget.value ? Number(e.currentTarget.value) : null;
              save();
            }}
          >
            <option value="">
              {slot.id === 'pitch' ? 'None (fly level)' : slot.id === 'velocity' ? 'None' : 'Choose a saved value'}
            </option>
            {#each numbers() as entry (entry.id)}
              <option value={String(entry.id)}>{title(entry)}</option>
            {/each}
          </select>
          <span class="now mono">{row(fly[slot.id])?.value ?? ''}</span>
          <span class="dim hint">{slot.hint}</span>
        {/each}
      </section>
      {#if !numbers().length}<p class="warn">The saved list is empty. Add your position and camera angle to it first.</p>{/if}
      {#if repeated}<p class="warn">The same value is chosen twice.</p>{/if}

      <h3>Keys</h3>
      <div class="keys">
        {#each KEYS as item (item.id)}
          <div>
            <span class="dim">{item.label}</span>
            <KeyButton
              label={item.label}
              value={asKey(fly[item.id])}
              onchange={(key) => {
                fly[item.id] = key && { vk: key.vk, label: key.label };
                save();
              }}
            />
          </div>
        {/each}
      </div>
      <label class="speed">
        <span>Speed</span>
        <input class="mono" aria-label="Speed" bind:value={fly.speed} onchange={save} />
        <span class="dim">per second; three times that with Faster held</span>
        {#if badSpeed}<span class="warn">Enter a number</span>{/if}
      </label>

      <h3>If it goes the wrong way</h3>
      <div class="fixes">
        <label>
          Forward is off by
          <select aria-label="Forward is off by" bind:value={fly.turn} onchange={save}>
            <option value={0}>nothing</option>
            <option value={90}>90°</option>
            <option value={180}>180°</option>
            <option value={270}>270°</option>
          </select>
        </label>
        <label><input type="checkbox" bind:checked={fly.reverseTurn} onchange={save} />Turning is backwards</label>
        <label><input type="checkbox" bind:checked={fly.swapSides} onchange={save} />Left and right are swapped</label>
        <label><input type="checkbox" bind:checked={fly.reversePitch} onchange={save} />Looking up flies down</label>
        <label><input type="checkbox" bind:checked={fly.radians} onchange={save} />Angles are radians (about -3 to 3)</label>
      </div>
    </div>

    <footer>
      <button class="power" class:on aria-pressed={on} disabled={!ready || searching} onclick={turn}>{on ? 'On' : 'Off'}</button>
      <span class="dim">
        {ready ? 'Moves only while the game is focused. Starts off every time.' : 'Choose X, height, Z and yaw first.'}
      </span>
    </footer>
  </div>
</div>

<style>
  .dialog { width: min(720px, 96vw); max-height: 92vh; padding: 12px 14px 14px; }
  .body { flex: 1; min-height: 0; overflow: auto; display: grid; gap: 10px; align-content: start; }
  p { margin: 0; max-width: 75ch; }
  h3 { margin: 4px 0 0; font-size: 14px; }
  .find { display: flex; align-items: center; gap: 10px; }
  .find button { flex: none; }
  section { display: grid; grid-template-columns: auto minmax(0, 240px) 90px minmax(0, 1fr); align-items: center; gap: 6px 10px; }
  .now { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .keys { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); gap: 8px; }
  .keys div { display: grid; gap: 3px; }
  .speed, footer, .fixes label { display: flex; align-items: center; gap: 8px; }
  .speed input { width: 80px; }
  .fixes { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 6px 16px; }
  .warn { color: var(--warn); }
  footer { padding-top: 12px; }
  .power { min-width: 62px; }
  .power.on { background: var(--live); border-color: var(--live); color: var(--on-live); font-weight: 600; }
</style>
