/** Fewer values than this say nothing about what is normal. */
const MIN_VALUES = 4;

const median = (sorted: number[]) => {
  const mid = sorted.length >> 1;
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
};

/**
 * Marks values far away from where most of them sit, e.g. -1221 in a list of
 * values around -10. Marks nothing unless there is a clear cluster.
 */
export function unlikely(values: string[]): boolean[] {
  const numbers = values.map((v) => (v === '??' ? null : Number(v.replace('inf', 'Infinity'))));
  const finite = numbers.filter((n): n is number => n !== null && Number.isFinite(n)).sort((a, b) => a - b);
  const none = values.map(() => false);
  if (finite.length < MIN_VALUES) return none;

  const middle = median(finite);
  const typical = median(finite.map((n) => Math.abs(n - middle)).sort((a, b) => a - b));
  const spread = Math.max(typical * 8, Math.abs(middle) * 0.5, 1);
  const near = (n: number) => Math.abs(n - middle) <= spread;
  if (finite.filter(near).length < finite.length * 0.6) return none;

  // NaN and infinity count as unlikely too; unreadable values do not.
  return numbers.map((n) => n !== null && !near(n));
}
