import { Types } from "komodo_client";
import React from "react";
import { ServerComponents } from "./server";
import { AlerterComponents } from "./alerter";

/**
 * The resource types the UI still reads by id. Updates and alerts also
 * name types of removed features: lib/targets.ts keeps those complete.
 */
export type UsableResource = "Server" | "Alerter";
export type UsableResourceTarget = Extract<
  Types.ResourceTarget,
  { type: UsableResource }
>;

// Kept in lib/targets.ts (no `@/` imports), where the node tests check
// the list against the generated types.
export { RESOURCE_TARGETS, isResourceType } from "@/lib/targets";

export const ResourceComponents: {
  [key in UsableResource]: RequiredResourceComponents;
} = {
  Server: ServerComponents,
  Alerter: AlerterComponents,
};

type IdComponentWithSize = React.FC<{
  id?: string;
  size?: string | number;
  noColor?: boolean;
}>;

/**
 * A type depending on the resource type (its config, info, list item
 * info, query specifics or sort field), where the resource type is only
 * known at runtime: the `ResourceComponents` map, `List${type}s` requests.
 * TypeScript can't pair these with a resource type known at runtime.
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any -- the per resource type types can't be paired with a resource type only known at runtime
export type ResourceTypeDependent = any;

export interface RequiredResourceComponents<
  ListItemInfo = ResourceTypeDependent,
> {
  useListItem: (
    id: string | undefined,
    useName?: boolean,
  ) => Types.ResourceListItem<ListItemInfo> | undefined;

  /** Icon for the resource */
  Icon: IdComponentWithSize;
}
