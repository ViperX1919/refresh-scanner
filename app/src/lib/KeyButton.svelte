<script lang="ts">
  import { capture, keyFromEvent, keyLabel, type Key } from './keys.svelte';

  let {
    value,
    label,
    modifiers = false,
    disabled = false,
    onchange,
  }: {
    value: Key | null;
    label: string;
    /** Allow Ctrl, Shift and Alt combinations. */
    modifiers?: boolean;
    disabled?: boolean;
    onchange: (key: Key | null) => void;
  } = $props();

  let waiting = $state(false);

  function stop() {
    waiting = false;
    capture.active = false;
  }

  function start() {
    waiting = true;
    capture.active = true;
  }

  function keydown(event: KeyboardEvent) {
    if (!waiting) return;
    event.preventDefault();
    event.stopPropagation();
    // Wait for the real key when a modifier goes down first.
    if (modifiers && ['Control', 'Shift', 'Alt'].includes(event.key)) return;
    if (event.key === 'Escape') return stop();
    onchange(event.key === 'Backspace' ? null : keyFromEvent(event, modifiers));
    stop();
  }
</script>

<svelte:window onkeydowncapture={keydown} />

<button
  type="button"
  aria-label={label}
  title="Click, then press a key. Backspace clears, Escape cancels."
  class:waiting
  {disabled}
  onclick={start}
  onblur={stop}
>
  {waiting ? 'Press a key…' : keyLabel(value)}
</button>

<style>
  button { min-width: 0; padding: 4px 8px; overflow: hidden; text-overflow: ellipsis; }
  button { font-family: var(--mono); font-weight: 700; }
  button.waiting { border-color: var(--live); color: var(--live); }
</style>
