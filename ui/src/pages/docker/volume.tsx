import ContainersSection from "@/components/docker/containers-section";
import DockerLabelsSection from "@/components/docker/labels-section";
import DockerMissing from "@/components/docker/missing";
import DockerOptions from "@/components/docker/options";
import InspectSection from "@/components/inspect-section";
import SizeCell from "@/components/docker/size-cell";
import { measuredVolume } from "@/lib/disk";
import { useRead, useSetTitle } from "@/lib/hooks";
import { useServer } from "@/resources/server";
import ResourceSubPage from "@/resources/sub-page";
import { ICONS } from "@/lib/icons";
import { DataTable } from "mogh_ui";
import { Section } from "mogh_ui";
import { Center, Group, Loader, Text } from "@mantine/core";
import { useParams } from "react-router-dom";

export default function Volume() {
  const { type, id, volume } = useParams() as {
    type: string;
    id: string;
    volume: string;
  };
  if (type !== "servers") {
    return (
      <Center h="50vh">
        <Text>This resource type does not have any volumes.</Text>
      </Center>
    );
  }
  return <VolumeInner serverId={id} volumeName={volume} />;
}

function VolumeInner({
  serverId,
  volumeName,
}: {
  serverId: string;
  volumeName: string;
}) {
  const server = useServer(serverId);
  useSetTitle(`${server?.name} | Volume | ${volumeName}`);

  const {
    data: volume,
    isPending,
    error,
  } = useRead("InspectVolume", { server: serverId, volume: volumeName });

  const containers = useRead(
    "ListContainers",
    {
      server: serverId,
    },
    { refetchInterval: 10_000 },
  ).data?.filter((container) => container.volumes?.includes(volumeName));

  // Docker doesn't tell it here, a scan measures it.
  const scans = useRead("ListLatestDiskScans", {}).data;

  if (error) {
    return (
      <DockerMissing
        type="Volume"
        serverId={serverId}
        name={volumeName}
        error={error}
      />
    );
  }

  if (isPending || !volume) {
    return (
      <Center h="30vh">
        <Loader size="xl" />
      </Center>
    );
  }

  const unused = containers && containers.length === 0 ? true : false;

  const intention = unused ? "Critical" : "Good";

  const scope = volume.Scope;
  const details = {
    Driver: volume.Driver,
    Scope: scope,
    CreatedAt: volume.CreatedAt,
  };

  return (
    <ResourceSubPage
      entityTypeName="Volume"
      serverId={serverId}
      name={volumeName}
      icon={ICONS.Volume}
      intent={intention}
      state={unused ? "No containers" : "Has containers"}
      info={
        scope && (
          <Group gap="xs">
            <Text c="dimmed">Scope:</Text>
            <Text>{scope}</Text>
          </Group>
        )
      }
    >
      {containers && containers.length > 0 && (
        <ContainersSection serverId={serverId} containers={containers} />
      )}

      {/* TOP LEVEL VOLUME INFO */}
      <Section title="Details" icon={<ICONS.Info size="1.3rem" />}>
        <DataTable
          tableKey="volume-info"
          data={[details]}
          columns={[
            {
              accessorKey: "Driver",
              header: "Driver",
            },
            {
              accessorKey: "Scope",
              header: "Scope",
            },
            {
              accessorKey: "CreatedAt",
              header: "Created At",
            },
            {
              id: "Size",
              header: "Size",
              cell: () => (
                <SizeCell
                  {...measuredVolume(
                    scans ?? [],
                    serverId,
                    volumeName,
                    volume.CreatedAt,
                  )}
                  not_scanned={
                    scans && !scans.some((scan) => scan.server_id === serverId)
                  }
                />
              ),
            },
          ]}
        />
        {volume.Options && (
          <DockerOptions options={Object.entries(volume.Options)} />
        )}
      </Section>

      <InspectSection json={volume} showToggle />

      <DockerLabelsSection labels={volume.Labels} />
    </ResourceSubPage>
  );
}
