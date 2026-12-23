import { Types } from "komodo_client";
import { ColorIntention } from "mogh_ui";

export function serverStateIntention(
  state: Types.ServerState | undefined,
  versionMismatch: boolean,
): ColorIntention {
  switch (state) {
    case Types.ServerState.Ok:
      // If there's a version mismatch and the server is "Ok", show warning instead
      return versionMismatch ? "Warning" : "Good";
    case Types.ServerState.NotOk:
      return "Critical";
    case Types.ServerState.Disabled:
      return "Neutral";
    case undefined:
      return "None";
  }
}

/** Running, but the Docker healthcheck reports `unhealthy`. */
export function isContainerUnhealthy(
  state?: Types.ContainerStateStatusEnum,
  health?: Types.HealthStatusEnum,
) {
  return (
    state === Types.ContainerStateStatusEnum.Running &&
    health === Types.HealthStatusEnum.Unhealthy
  );
}

export function containerStateIntention(
  state?: Types.ContainerStateStatusEnum,
  health?: Types.HealthStatusEnum,
): ColorIntention {
  if (isContainerUnhealthy(state, health)) {
    return "Critical";
  }
  switch (state) {
    case undefined:
      return "None";
    case Types.ContainerStateStatusEnum.Running:
      return "Good";
    case Types.ContainerStateStatusEnum.Paused:
      return "Warning";
    case Types.ContainerStateStatusEnum.Empty:
      return "Unknown";
    default:
      return "Critical";
  }
}

export function alertLevelIntention(
  level: Types.SeverityLevel,
): ColorIntention {
  switch (level) {
    case Types.SeverityLevel.Ok:
      return "Good";
    case Types.SeverityLevel.Warning:
      return "Warning";
    case Types.SeverityLevel.Critical:
      return "Critical";
  }
}
