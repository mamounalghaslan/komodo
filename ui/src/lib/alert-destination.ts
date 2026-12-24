// Which alerts an alert destination (an Alerter) gets.
//
// No `@/` imports: `node --test src/lib/alert-destination.test.mjs`
// loads this file directly.

import type { Types } from "komodo_client";
import { LIVE_KINDS, type LiveKind } from "./alert-kinds.ts";

/**
 * - `All`: every server.
 * - `Only`: the listed servers.
 * - `Except`: every server but the listed ones.
 */
export type ServerFilterMode = "All" | "Only" | "Except";

export interface ServerFilter {
  mode: ServerFilterMode;
  /** Server ids, empty for `All`. */
  servers: string[];
}

type Lists = Pick<Types.AlerterConfig, "resources" | "except_resources">;

const serversOf = (targets: Types.ResourceTarget[] | undefined) =>
  (targets ?? []).filter(({ type }) => type === "Server").map(({ id }) => id);

/** What the lists of an Alerter mean for the servers. */
export function serverFilter(config: Partial<Lists>): ServerFilter {
  const except = serversOf(config.except_resources);
  if (config.resources?.length) {
    // Also when it names no server at all: Core then sends nothing
    // about a server.
    return {
      mode: "Only",
      servers: serversOf(config.resources).filter((id) => !except.includes(id)),
    };
  }
  return except.length
    ? { mode: "Except", servers: except }
    : { mode: "All", servers: [] };
}

/**
 * The lists which make `filter`. Entries of other types (Stacks and the
 * like, from before 3.0) are kept, unless they contradict it: as long
 * as `resources` has any entry, Core sends only about those.
 */
export function withServerFilter(
  config: Partial<Lists>,
  filter: ServerFilter,
): Lists {
  const others = (targets: Types.ResourceTarget[] | undefined) =>
    (targets ?? []).filter(({ type }) => type !== "Server");
  const servers = filter.servers.map((id) => ({ type: "Server" as const, id }));
  return {
    resources:
      filter.mode === "Only" ? [...others(config.resources), ...servers] : [],
    except_resources: [
      ...others(config.except_resources),
      ...(filter.mode === "Except" ? servers : []),
    ],
  };
}

/** Whether two filters are the same, whatever the order of the servers. */
export function sameServerFilter(a: ServerFilter, b: ServerFilter) {
  return (
    a.mode === b.mode &&
    a.servers.length === b.servers.length &&
    a.servers.every((id) => b.servers.includes(id))
  );
}

type Kinds = Types.AlerterConfig["alert_types"];

/**
 * The kinds of alert a destination gets, of those Komodo still opens.
 * Undefined when it isn't limited to some.
 */
export function liveKinds(kinds: Kinds): LiveKind[] | undefined {
  return kinds?.length
    ? LIVE_KINDS.filter((kind) => kinds.includes(kind))
    : undefined;
}

/**
 * The kinds of a destination which is switched on. One limited to
 * kinds Komodo no longer has (the upgrade switches those off) would
 * send nothing: it gets all.
 */
export function kindsWhenSwitchedOn(kinds: Kinds): Kinds {
  return liveKinds(kinds)?.length === 0 ? [] : kinds;
}
