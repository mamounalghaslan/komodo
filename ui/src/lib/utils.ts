import { CSSProperties } from "react";
import { UsableResource } from "@/resources";
import { Types } from "komodo_client";
import { RowSelectionState } from "@tanstack/react-table";
import { Crumb } from "mogh_ui";

export function versionIsNone(version?: Types.Version) {
  if (!version) return true;
  return version.major === 0 && version.minor === 0 && version.patch === 0;
}

/**
 * Returns true if the search term is shorthand for the given resource type keyword,
 * eg. term 'cont' matches keyword 'containers'. This lets searches like 'cont my-name'
 * scope to containers matching 'my-name'. Requires at least 3 characters so short
 * terms like 'on' are still used to search by name.
 */
export function termMatchesTypeKeyword(keyword: string, term: string) {
  return term.length >= 3 && keyword.startsWith(term);
}

export function usableResourcePath(resource: UsableResource) {
  return `${resource.toLowerCase()}s`;
}

/** The `Get<Type>` params of a resource, eg. `{ server: id }`. */
export function usableResourceGetParams(
  type: UsableResource,
  id: string,
): Extract<Types.ReadRequest, { type: `Get${UsableResource}` }>["params"] {
  return type === "Server" ? { server: id } : { alerter: id };
}

/**
 * The `ListUpdates` query leaving out the no-op Updates: the runs which
 * found nothing to do (eg. a Deploy If Changed which detected no changes).
 * `null` matches the Updates from before `no_op` existed.
 */
export const NOT_NO_OP_QUERY = { no_op: { $in: [false, null] } };

export function getUpdateQuery(target: Types.ResourceTarget) {
  return {
    "target.type": target.type,
    "target.id": target.id,
  };
}

export function setSelectedStateHandler(
  state: React.SetStateAction<RowSelectionState>,
  selectionState: RowSelectionState,
  setSelectedList: (list: string[]) => void,
) {
  switch (typeof state) {
    case "function":
      setSelectedList(
        Object.entries(state(selectionState))
          .filter((item) => item[1])
          .map((item) => item[0]),
      );
      break;
    case "object":
      setSelectedList(
        Object.entries(state)
          .filter((item) => item[1])
          .map((item) => item[0]),
      );
      break;
  }
}

/**
 * Crumb linking to the list page for a resource type. The servers are
 * listed on the dashboard.
 */
export function resourceTypeCrumb(type: UsableResource): Crumb {
  if (type === "Server") return { label: "Dashboard", to: "/" };
  const name = type;
  return { label: `${name}s`, to: `/${usableResourcePath(type)}` };
}

// Kept in lib/drafts.ts (no `@/` imports), where the node tests reach
// them.
export { clearLocalDrafts, userDraftKey } from "@/lib/drafts";

/**
 * Whether the user has a password: their own, or one added to an account
 * which signed up through GitHub, Google or OIDC before v3.
 * The password (hash) itself is always sanitized away by Core.
 */
export function userPasswordSet(user: Types.User) {
  if (user.config.type === "Local" && user.config.data.password) {
    return true;
  }
  const linked = user.linked_logins?.Local;
  return linked?.type === "Local" && !!linked.data.password;
}

/**
 * Styles for MultiSelect / TagsInput which keep the selected pills on a
 * single horizontally scrolling row (scrollbar hidden) instead of wrapping
 * and growing the input, with a fixed width search field. Pair with `maw`
 * on the component to cap the total width.
 */
export function multiSelectStyles(
  inputWidth = 160,
): Record<"pillsList" | "pill" | "inputField", CSSProperties> {
  return {
    pillsList: {
      flexWrap: "nowrap",
      overflowX: "auto",
      scrollbarWidth: "none",
    },
    pill: { flexShrink: 0 },
    inputField: { width: inputWidth },
  };
}
