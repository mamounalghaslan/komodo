import { ContainerPort } from "@/components/docker/container-ports";
import DockerMissing from "@/components/docker/missing";
import DockerResourceLink from "@/components/docker/link";
import { containerStateIntention } from "@/lib/color";
import { fmtContainerState } from "@/lib/formatting";
import { useContainerPortsMap, useRead, useSetTitle } from "@/lib/hooks";
import { useServer } from "@/resources/server";
import { ICONS } from "@/lib/icons";
import { Section } from "mogh_ui";
import { Center, Loader, Text } from "@mantine/core";
import { Types } from "komodo_client";
import { useParams } from "react-router-dom";
import { DataTable } from "mogh_ui";
import DockerLabelsSection from "@/components/docker/labels-section";
import ContainerTabs from "./tabs";
import ResourceSubPage from "@/resources/sub-page";

export default function Container() {
  const {
    type,
    id: serverId,
    container: containerName,
  } = useParams() as {
    type: string;
    id: string;
    container: string;
  };
  if (type !== "servers") {
    return (
      <Center h="50vh">
        <Text>This resource type does not have any containers.</Text>
      </Center>
    );
  }
  return <ContainerInner serverId={serverId} containerName={containerName} />;
}

function ContainerInner({
  serverId,
  containerName,
}: {
  serverId: string;
  containerName: string;
}) {
  const server = useServer(serverId);
  useSetTitle(`${server?.name} | Container | ${containerName}`);
  const containers = useRead(
    "ListContainers",
    {
      server: serverId,
    },
    { refetchInterval: 10_000 },
  ).data;
  const listContainer = containers?.find(
    (container) => container.name === containerName,
  );
  const {
    data: inspect,
    isPending: inspectPending,
    error: inspectError,
  } = useRead(
    "InspectContainer",
    {
      server: serverId,
      container: containerName,
    },
    // Not listed (anymore): this tells whether it is there.
    { refetchInterval: containers && !listContainer ? 10_000 : false },
  );
  const portsMap = useContainerPortsMap(listContainer?.ports ?? []);

  const state = listContainer?.state ?? Types.ContainerStateStatusEnum.Empty;
  const health = listContainer?.health;
  const intention = containerStateIntention(state, health);

  if (!listContainer && inspectError) {
    return (
      <DockerMissing
        type="Container"
        serverId={serverId}
        name={containerName}
        error={inspectError}
      />
    );
  }
  if (!listContainer && inspectPending) {
    return (
      <Center h="30vh">
        <Loader size="xl" />
      </Center>
    );
  }

  return (
    <ResourceSubPage
      entityTypeName="Container"
      serverId={serverId}
      name={containerName}
      icon={ICONS.Container}
      intent={intention}
      state={fmtContainerState(state, health)}
      status={listContainer?.status}
      info={
        <>
          {listContainer?.image && (
            <DockerResourceLink
              type="Image"
              serverId={serverId}
              name={listContainer.image}
              id={listContainer.image_id}
            />
          )}
          {listContainer?.networks?.map((network) => (
            <DockerResourceLink
              key={network}
              type="Network"
              serverId={serverId}
              name={network}
            />
          ))}
          {listContainer?.volumes?.map((volume) => (
            <DockerResourceLink
              key={volume}
              type="Volume"
              serverId={serverId}
              name={volume}
            />
          ))}
          {Object.entries(portsMap).map(([hostPort, ports]) => (
            <ContainerPort
              key={hostPort}
              hostPort={hostPort}
              ports={ports}
              serverId={serverId}
            />
          ))}
        </>
      }
    >
      <ContainerTabs
        server={serverId}
        container={containerName}
        state={state}
        intent={intention}
        inspect={inspect}
        inspectPending={inspectPending}
        inspectError={!!inspectError}
      />

      {/* TOP LEVEL CONTAINER INFO */}
      {listContainer && (
        <Section title="Details" icon={<ICONS.Info size="1.3rem" />}>
          <DataTable
            tableKey="container-info"
            data={[listContainer]}
            columns={[
              {
                header: "ID",
                accessorKey: "id",
              },
              {
                header: "Image",
                accessorKey: "image",
              },
              {
                header: "Network Mode",
                accessorKey: "network_mode",
              },
              {
                header: "Networks",
                accessorKey: "networks",
              },
            ]}
          />
        </Section>
      )}

      <DockerLabelsSection labels={inspect?.Config?.Labels} />
    </ResourceSubPage>
  );
}
