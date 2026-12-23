// System stats as shown in the stat cards.
//
// No `@/` imports: `node --test src/lib/stats.test.mjs` loads this
// file directly.

/**
 * `used` as a percentage of `total`, `undefined` when it isn't known:
 * no stats (the server unreachable or disabled) or a total of 0, which
 * made `0 / 0` a "NaN%".
 */
export function usagePercent(
  used: number | undefined,
  total: number | undefined,
) {
  if (!total) return undefined;
  const percent = ((used ?? 0) / total) * 100;
  return Number.isFinite(percent) ? percent : undefined;
}

/** Used of total GB, short enough for a table cell: "71/80 GB", "5.9/7.3 TB". */
export function fmtUsedOfTotal(usedGb: number, totalGb: number) {
  if (totalGb >= 1024) {
    return `${(usedGb / 1024).toFixed(1)}/${(totalGb / 1024).toFixed(1)} TB`;
  }
  return `${usedGb.toFixed(0)}/${totalGb.toFixed(0)} GB`;
}
