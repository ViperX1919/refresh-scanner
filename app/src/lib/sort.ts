import type { Order } from './api';

/** Clicking a header goes: ascending, descending, back to the original order. */
export function nextOrder<C extends string>(current: Order<C> | null, by: C): Order<C> | null {
  if (current?.by !== by) return { by, descending: false };
  return current.descending ? null : { by, descending: true };
}

/** Numbers by size, other text alphabetically. Unreadable values go last. */
export function compareCells(a: string, b: string, descending: boolean): number {
  const missing = (v: string) => v === '' || v === '??' || v === 'NaN';
  if (missing(a) || missing(b)) return Number(missing(a)) - Number(missing(b));
  const [x, y] = [a, b].map((v) => Number(v.replace('inf', 'Infinity')));
  const order = Number.isNaN(x) || Number.isNaN(y) ? a.localeCompare(b, undefined, { numeric: true }) : Math.sign(x - y) || 0;
  return descending ? -order : order;
}
