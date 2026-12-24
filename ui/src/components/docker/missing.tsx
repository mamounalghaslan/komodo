import { requestErrorMessage, useInvalidate } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { useServer } from "@/resources/server";
import ResourceSubPage from "@/resources/sub-page";
import { Text } from "@mantine/core";
import { Types } from "tegu_client";
import { useEffect, useRef } from "react";
import { DockerResourceType } from ".";

/** The page of a Docker object which couldn't be loaded: it says why. */
export default function DockerMissing({
  type,
  serverId,
  name,
  error,
}: {
  type: DockerResourceType;
  serverId: string;
  name: string;
  /** Why the request for it failed. */
  error: unknown;
}) {
  const server = useServer(serverId);
  const off =
    server?.info.state === Types.ServerState.NotOk
      ? "offline"
      : server?.info.state === Types.ServerState.Disabled
        ? "disabled"
        : undefined;

  // Asks again when the server is back.
  const inv = useInvalidate();
  const wasOff = useRef(off);
  useEffect(() => {
    if (wasOff.current && !off) {
      inv([`Inspect${type}`], ["ListImageHistory"]);
    }
    wasOff.current = off;
  }, [off, inv, type]);

  const notFound = (error as { status?: number } | undefined)?.status === 404;
  return (
    <ResourceSubPage
      entityTypeName={type}
      serverId={serverId}
      name={name}
      icon={ICONS[type]}
      intent={off || !notFound ? "Critical" : "Neutral"}
      state={off ? `Server ${off}` : notFound ? "Not found" : "Unknown"}
    >
      <Text role="alert">
        {off
          ? `${server?.name} is ${off}, so its ${type.toLowerCase()}s can't be shown.`
          : requestErrorMessage(error)}
      </Text>
    </ResourceSubPage>
  );
}
