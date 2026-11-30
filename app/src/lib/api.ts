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
  | { kind: 'between'; min: string; max: string }
  | { kind: 'unknown' | 'changed' | 'unchanged' | 'increased' | 'decreased' };

export type CompareKind = Compare['kind'];

export interface ScanOptions {
  writable_only: boolean;
  include_mapped: boolean;
  aligned: boolean;
}

export interface ProcessInfo {
  pid: number;
  name: string;
  title: string | null;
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
}

export interface AutoEvent {
  state: 'waiting' | 'refreshed' | 'narrowed' | 'interrupted' | 'nothing' | 'stopped';
  direction: 'idle' | 'up' | 'down' | 'paused';
  count: number;
  error: string | null;
}

export const api = {
  setHotkeys: (hotkeys: { action: string; key: Key }[]) => invoke<void>('set_hotkeys', { hotkeys }),
  startAuto: (up: Key, down: Key) => invoke<void>('start_auto', { up, down }),
  stopAuto: () => invoke<void>('stop_auto'),
  listProcesses: () => invoke<ProcessInfo[]>('list_processes'),
  status: () => invoke<Status | null>('status'),
  attach: (pid: number) => invoke<Status>('attach', { pid }),
  firstScan: (valueType: ValueType, compare: Compare, options: ScanOptions) =>
    invoke<{ count: number }>('first_scan', { valueType, compare, options }),
  nextScan: (compare: Compare) => invoke<{ count: number }>('next_scan', { compare }),
  newScan: () => invoke<void>('new_scan'),
  cancelScan: () => invoke<void>('cancel_scan'),
  scanProgress: () => invoke<number>('scan_progress'),
  results: (offset: number, limit: number) => invoke<Row[] | null>('results', { offset, limit }),
  listAdd: (addresses: string[]) => invoke<void>('list_add', { addresses }),
  listAddManual: (address: string, name: string, valueType: ValueType, length: number) =>
    invoke<void>('list_add_manual', { address, name, valueType, length }),
  listEntries: () => invoke<ListRow[]>('list_entries'),
  listEdit: (id: number, name: string, group: string) => invoke<void>('list_edit', { id, name, group }),
  listSetGroup: (ids: number[], group: string) => invoke<void>('list_set_group', { ids, group }),
  listRemove: (ids: number[]) => invoke<void>('list_remove', { ids }),
  listSetValue: (ids: number[], value: string) => invoke<void>('list_set_value', { ids, value }),
  listFreeze: (ids: number[], frozen: boolean) => invoke<void>('list_freeze', { ids, frozen }),
};
