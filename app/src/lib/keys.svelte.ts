export interface Key {
  /** Windows virtual-key code. */
  vk: number;
  ctrl: boolean;
  shift: boolean;
  alt: boolean;
  label: string;
}

export const HOTKEY_ACTIONS = [
  { id: 'increased', label: 'Increased' },
  { id: 'decreased', label: 'Decreased' },
  { id: 'unchanged', label: 'Unchanged' },
  { id: 'changed', label: 'Changed' },
] as const;
export type HotkeyAction = (typeof HOTKEY_ACTIONS)[number]['id'];

export const PRESETS = [
  { id: 'x', label: 'X position' },
  { id: 'y', label: 'Y position' },
  { id: 'custom', label: 'Something else' },
] as const;
export type Preset = (typeof PRESETS)[number]['id'];

const plain = (vk: number, label: string): Key => ({ vk, label, ctrl: false, shift: false, alt: false });

interface Settings {
  hotkeys: Record<HotkeyAction, Key | null>;
  /** The keys that make the value go up and down. */
  auto: Record<Preset, { up: Key | null; down: Key | null }>;
  preset: Preset;
}

const defaults = (): Settings => ({
  hotkeys: {
    increased: plain(0x75, 'F6'),
    decreased: plain(0x76, 'F7'),
    unchanged: plain(0x77, 'F8'),
    changed: plain(0x78, 'F9'),
  },
  auto: {
    x: { up: plain(0x44, 'D'), down: plain(0x41, 'A') },
    y: { up: plain(0x57, 'W'), down: plain(0x53, 'S') },
    custom: { up: null, down: null },
  },
  preset: 'x',
});

const STORE = 'refresh.keys';

function load(): Settings {
  const base = defaults();
  try {
    const saved = JSON.parse(localStorage.getItem(STORE) ?? '{}') as Partial<Settings>;
    return {
      hotkeys: { ...base.hotkeys, ...saved.hotkeys },
      auto: { ...base.auto, ...saved.auto },
      preset: saved.preset ?? base.preset,
    };
  } catch {
    return base;
  }
}

export const settings = $state<Settings>(load());

export function saveSettings() {
  try {
    localStorage.setItem(STORE, JSON.stringify(settings));
  } catch {
    // Not being able to remember keys is harmless.
  }
}

/** True while a button is waiting for the user to press a key. */
export const capture = $state({ active: false });

export function keyLabel(key: Key | null) {
  if (!key) return 'Not set';
  return [key.ctrl && 'Ctrl', key.shift && 'Shift', key.alt && 'Alt', key.label].filter(Boolean).join('+');
}

export function keyFromEvent(event: KeyboardEvent, withModifiers: boolean): Key {
  const label = event.code.replace(/^(Key|Digit)/, '').replace(/^Arrow/, 'Arrow ');
  return {
    // keyCode is the Windows virtual-key code in WebView2, which is what we need.
    vk: event.keyCode,
    label,
    ctrl: withModifiers && event.ctrlKey,
    shift: withModifiers && event.shiftKey,
    alt: withModifiers && event.altKey,
  };
}

export const matches = (key: Key | null, event: KeyboardEvent) =>
  !!key &&
  key.vk === event.keyCode &&
  key.ctrl === event.ctrlKey &&
  key.shift === event.shiftKey &&
  key.alt === event.altKey;
