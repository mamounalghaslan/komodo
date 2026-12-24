import { Types } from "komodo_client";
import { fmtUpperCamelcase } from "mogh_ui";
import { liveKindName } from "@/lib/alert-kinds";
import { isContainerUnhealthy } from "@/lib/color";
import { fmtTimeOfDay } from "@/lib/timezone";

export const fmtVersion = (version: Types.Version | undefined) => {
  if (!version) return "...";
  const { major, minor, patch } = version;
  if (major === 0 && minor === 0 && patch === 0) return "Latest";
  return `v${major}.${minor}.${patch}`;
};

/** Also for the removed types, which history still names. */
export function fmtResourceType(type: string) {
  if (type === "ResourceSync") {
    return "Resource Sync";
  }
  return type;
}

/** What an Update did. Core's name for an alert destination is Alerter. */
export function fmtOperation(operation: string) {
  return fmtUpperCamelcase(operation).replace("Alerter", "Alert Destination");
}

/** Also for the kinds of alert older versions had. */
export function fmtAlertKind(kind: string) {
  return liveKindName(kind) ?? fmtUpperCamelcase(kind);
}

/** Kinds of alert within a sentence, eg. "disk usage and job failed". */
export function fmtAlertKinds(kinds: string[]) {
  return kinds.map((kind) => fmtAlertKind(kind).toLowerCase()).join(" and ");
}

/**
 * The container state for display, including the healthcheck
 * status when it is `unhealthy`, e.g. `running (unhealthy)`.
 */
export function fmtContainerState(
  state: Types.ContainerStateStatusEnum | undefined,
  health?: Types.HealthStatusEnum,
): string | undefined {
  if (isContainerUnhealthy(state, health)) {
    return `${state} (unhealthy)`;
  }
  return state;
}

export function fmtPortMount(port: Types.Port) {
  return `${port.IP ? port.IP + ":" : ""}${port.PublicPort ?? "NONE"}:${port.PrivatePort ?? "NONE"}${port.Type ? "/" + port.Type : ""}`;
}

export function fmtMaintenanceWindowTime(window: Types.MaintenanceWindow) {
  const time = fmtTimeOfDay(window.hour ?? 0, window.minute ?? 0);
  return `${time} ${window.timezone ? `(${window.timezone})` : ""}`;
}
