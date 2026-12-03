import { invoke } from '@tauri-apps/api/core';
import type { Key } from './keys.svelte';

/** Drag type for scan results dropped on the address list. */
export const DRAG_RESULTS = 'application/x-refresh-results';

export type ValueType = 'i8' | 'i16' | 'i32' | 'i64' | 'f32' | 'f64' | 'text' | 'utf16' | 'bytes';

export const VALUE_TYPES: { id: ValueType; label: string }[] = [
  { id: 'i8', label: '1 byte' },
  { id: 'i16', label: '2 bytes' },
  { id: 'i32', label: '4 bytes' },
  { id: 'i64', label: '8 bytes' },
  { id: 'f32', label: 'Float' },
  { id: 'f64', label: 'Double' },
  { id: 'text', label: 'Text' },
  { id: 'utf16', label: 'Text (UTF-16)' },
  { id: 'bytes', label: 'Byte pattern' },
];

export const typeLabel = (t: ValueType) => VALUE_TYPES.find((v) => v.id === t)?.label ?? t;
export const isNumber = (t: ValueType) => !['text', 'utf16', 'bytes'].includes(t);

export type Compare =
  | { kind: 'exact'; value: string }
  | { kind: 'between'; min: string; max: string; junk: boolean; zeros: boolean }
  | { kind: 'unknown' | 'changed' | 'unchanged' | 'increased' | 'decreased' }
  | { kind: 'clean'; min: string; max: string; junk: boolean; zeros: boolean };

/** The scan types a user can pick; cleaning has its own button. */
export type CompareKind = Exclude<Compare['kind'], 'clean'>;

/** Most results the backend will put in order. */
export const SORT_LIMIT = 200_000;

export interface Order<Column extends string> {
  by: Column;
  descending: boolean;
}

export interface ScanOptions {
  writable_only: boolean;
  include_mapped: boolean;
  aligned: boolean;
}

export interface ProcessInfo {
  pid: number;
  name: string;
  title: string | null;
  /** Memory in use, in bytes; 0 if unknown. */
  memory: number;
}

export interface Status {
  pid: number;
  name: string;
  alive: boolean;
  pointerSize: number;
}

export interface Row {
  address: string;
  module: string | null;
  value: string;
  previous: string;
}

export interface ListRow {
  id: number;
  name: string;
  group: string;
  location: string;
  address: string | null;
  valueType: ValueType;
  value: string;
  frozen: boolean;
  stale: boolean;
  /** What lies around it was kept, so it can be found again. */
  canRefind: boolean;
}

export interface AutoEvent {
  state: 'waiting' | 'refreshed' | 'narrowed' | 'interrupted' | 'nothing' | 'stopped';
  filter: '' | 'increased' | 'decreased' | 'unchanged';
  count: number;
  error: string | null;
}

export type Direction = 'idle' | 'up' | 'down' | 'paused';

export type BindAction = 'increase' | 'decrease' | 'set';

export interface BoundKey {
  vk: number;
  label: string;
}

export interface Bind {
  key: BoundKey | null;
  action: BindAction;
  /** A speed per second, or the value to set. */
  amount: string;
  /** Ids of saved list entries. */
  targets: number[];
}

export interface BindGroup {
  /** 0 for a group not saved yet. */
  id: number;
  name: string;
  toggle: BoundKey | null;
  binds: Bind[];
}

export interface BindState {
  groups: BindGroup[];
  on: number[];
}

/** Which saved values to fly with, and how. `y` is height. */
export interface Fly {
  x: number | null;
  y: number | null;
  z: number | null;
  yaw: number | null;
  pitch: number | null;
  /** The first of three floats of physics speed, held at zero. */
  velocity: number | null;
  /** Distance per second, as typed. */
  speed: string;
  radians: boolean;
  /** Degrees added to the yaw. */
  turn: number;
  reverseTurn: boolean;
  reversePitch: boolean;
  swapSides: boolean;
  forward: BoundKey | null;
  back: BoundKey | null;
  left: BoundKey | null;
  right: BoundKey | null;
  up: BoundKey | null;
  down: BoundKey | null;
  boost: BoundKey | null;
  toggle: BoundKey | null;
}

export interface FlyState {
  fly: Fly;
  on: boolean;
}

/** Progress of Auto find. */
export interface FindEvent {
  message: string;
  done: boolean;
  saved: boolean;
}

/** The pointer search saved for one entry. */
export interface PointerJob {
  id: number;
  name: string;
  candidates: number;
  checks: number;
  restarts: number;
  /** The game has been restarted since the last check. */
  newRun: boolean;
  best: string;
  backups: number;
}

export interface PointerRunning {
  id: number;
  phase: string;
  fraction: number;
}

/** An address several of the possible pointers lead to. */
export interface Choice {
  address: string;
  pointers: number;
  value: string;
}

export interface PointerRow {
  /** Passed back to add it. */
  location: unknown;
  text: string;
  jumps: number;
  value: string;
  agrees: boolean;
}

export interface Dump {
  bytes: number[];
  /** Whether each byte could be read. */
  readable: boolean[];
}

/** One place in the program that touched the watched bytes. */
export interface WatchHit {
  address: string;
  /** `Module.dll+1A2B`, if it lies inside one. */
  place: string | null;
  count: number;
  text: string;
  registers: [string, string][];
  /** A register that held the start of the object, and how far in the value is. */
  base: { register: string; value: string; offset: number } | null;
  fixed: boolean;
}

export interface WatchState {
  running: boolean;
  total: number;
  error: string | null;
  hits: WatchHit[];
}

export const api = {
  memoryView: (address: string, length: number) => invoke<Dump>('memory_view', { address, length }),
  watchStart: (address: string, size: number, access: boolean) => invoke<void>('watch_start', { address, size, access }),
  watchState: () => invoke<WatchState | null>('watch_state'),
  watchStop: () => invoke<void>('watch_stop'),
  listAddNeighbour: (id: number, direction: -1 | 1) => invoke<number>('list_add_neighbour', { id, direction }),
  pointerList: (id: number, offset: number, limit: number) =>
    invoke<{ total: number; rows: PointerRow[] }>('pointer_list', { id, offset, limit }),
  pointerAdd: (id: number, locations: unknown[]) => invoke<number[]>('pointer_add', { id, locations }),
  pointerStart: (id: number) => invoke<void>('pointer_start', { id }),
  pointerRunning: () => invoke<PointerRunning | null>('pointer_running'),
  pointerCancel: () => invoke<void>('pointer_cancel'),
  pointerJobs: () => invoke<PointerJob[]>('pointer_jobs'),
  pointerCheck: (id: number) => invoke<Choice[]>('pointer_check', { id }),
  pointerConfirm: (id: number, address: string) => invoke<void>('pointer_confirm', { id, address }),
  pointerUndo: (id: number) => invoke<void>('pointer_undo', { id }),
  setHotkeys: (hotkeys: { action: string; key: Key }[]) => invoke<void>('set_hotkeys', { hotkeys }),
  startAuto: (up: Key[], down: Key[], walk: boolean) => invoke<void>('start_auto', { up, down, walk }),
  stopAuto: () => invoke<void>('stop_auto'),
  listProcesses: () => invoke<ProcessInfo[]>('list_processes'),
  status: () => invoke<Status | null>('status'),
  attach: (pid: number) => invoke<Status>('attach', { pid }),
  firstScan: (valueType: ValueType, compare: Compare, options: ScanOptions) =>
    invoke<{ count: number }>('first_scan', { valueType, compare, options }),
  nextScan: (compare: Compare) => invoke<{ count: number }>('next_scan', { compare }),
  newScan: () => invoke<void>('new_scan'),
  ignoreResults: (addresses: string[]) => invoke<{ count: number }>('ignore_results', { addresses }),
  cancelScan: () => invoke<void>('cancel_scan'),
  scanProgress: () => invoke<number>('scan_progress'),
  results: (offset: number, limit: number, order: Order<'address' | 'value' | 'previous'> | null) =>
    invoke<Row[] | null>('results', { offset, limit, order }),
  listAdd: (addresses: string[]) => invoke<number[]>('list_add', { addresses }),
  listAddManual: (address: string, name: string, valueType: ValueType, length: number) =>
    invoke<void>('list_add_manual', { address, name, valueType, length }),
  listEntries: () => invoke<ListRow[]>('list_entries'),
  listEdit: (id: number, name: string, group: string) => invoke<void>('list_edit', { id, name, group }),
  listSetGroup: (ids: number[], group: string) => invoke<void>('list_set_group', { ids, group }),
  listRemove: (ids: number[]) => invoke<void>('list_remove', { ids }),
  listSetValue: (ids: number[], value: string) => invoke<void>('list_set_value', { ids, value }),
  listFreeze: (ids: number[], frozen: boolean) => invoke<void>('list_freeze', { ids, frozen }),
  listCopy: (ids: number[]) => invoke<void>('list_copy', { ids }),
  listCopyResults: (addresses: string[]) => invoke<void>('list_copy_results', { addresses }),
  listPaste: () => invoke<number[]>('list_paste'),
  listRefind: (ids: number[]) => invoke<string>('list_refind', { ids }),
  getBinds: () => invoke<BindState>('get_binds'),
  setBinds: (groups: BindGroup[]) => invoke<BindState>('set_binds', { groups }),
  setBindOn: (id: number, on: boolean) => invoke<number[]>('set_bind_on', { id, on }),
  autoFindStart: () => invoke<void>('auto_find_start'),
  autoFindStop: () => invoke<void>('auto_find_stop'),
  getFly: () => invoke<FlyState>('get_fly'),
  setFly: (fly: Fly) => invoke<FlyState>('set_fly', { fly }),
  setFlyOn: (on: boolean) => invoke<boolean>('set_fly_on', { on }),
};
