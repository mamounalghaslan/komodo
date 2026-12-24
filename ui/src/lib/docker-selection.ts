// The rows picked in a containers table, for its delete button. It is
// one selection, keyed `${server_id} ${name}`, shared by the tables of
// all pages: without [keepRowSelection], rows picked on one Server (or
// on one page of /containers) would stay picked, unseen, in the next
// table, and be deleted with the ones picked there.
//
// No `@/` imports: `node --test src/lib/docker-selection.test.mjs`
// loads this file directly.

/** A docker table row's selection key. */
export function dockerSelectKey(
  serverId: string | undefined,
  name: string | undefined,
) {
  return `${serverId} ${name}`;
}

/**
 * The selected keys which are rows of the table shown (its Server's
 * rows, or the page's): the same array when every selected key is.
 */
export function keepRowSelection(
  selected: string[],
  rowKeys: string[],
): string[] {
  const rows = new Set(rowKeys);
  const kept = selected.filter((key) => rows.has(key));
  return kept.length === selected.length ? selected : kept;
}
