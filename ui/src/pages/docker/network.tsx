import { useRead, useSetTitle } from "@/lib/hooks";
import DockerLabelsSection from "@/components/docker/labels-section";
import DockerResourceLink from "@/components/docker/link";
import DockerMissing from "@/components/docker/missing";
import DockerOptions from "@/components/docker/options";
import InspectSection from "@/components/inspect-section";
import { useServer } from "@/resources/server";
import ResourceSubPage from "@/resources/sub-page";
import { ICONS } from "@/lib/icons";
import { DataTable, SortableHeader } from "mogh_ui";
import { Section } from "mogh_ui";
import { Center, Group, Loader, Text } from "@mantine/core";
import { Waypoints } from "lucide-react";
import { useParams } from "react-router-dom";

export default function Network() {
  const { type, id, network } = useParams() as {
    type: string;
    id: string;
    network: string;
  };
  if (type !== "servers") {
    return (
      <Center h="50vh">
        <Text>This resource type does not have any networks.</Text>
      </Center>
    );
  }
  return <NetworkInner serverId={id} networkName={network} />;
}

function NetworkInner({
  serverId,
  networkName,
}: {
  serverId: string;
  networkName: string;
}) {
  const server = useServer(serverId);
  useSetTitle(`${server?.name} | Network | ${networkName}`);

  const {
    data: network,
    isPending,
    error,
  } = useRead("InspectNetwork", { server: serverId, network: networkName });

  if (error) {
    return (
      <DockerMissing
        type="Network"
        serverId={serverId}
        name={networkName}
        error={error}
      />
    );
  }

  if (isPending || !network) {
    return (
      <Center h="30vh">
        <Loader size="xl" />
      </Center>
    );
  }

  const containers = Object.values(network.Containers ?? {});
  const ipamConfig =
    network.IPAM?.Config.map((config) => ({
      ...config,
      Driver: network.IPAM?.Driver,
    })) ?? [];

  const unused =
    !["none", "host", "bridge"].includes(networkName) && !containers.length;

  const intention = unused ? "Critical" : "Good";

  const id = network.Id;
  const details = {
    Driver: network.Driver,
    Scope: network.Scope,
    Attachable: network.Attachable,
    Internal: network.Internal,
  };

  return (
    <ResourceSubPage
      entityTypeName="Network"
      serverId={serverId}
      name={networkName}
      icon={ICONS.Network}
      intent={intention}
      // Docker only tells the running ones here.
      state={
        containers.length
          ? "Has containers"
          : unused
            ? "No running containers"
            : "System"
      }
      info={
        <>
          <Group gap="xs">
            <Text c="dimmed">IPV6:</Text>
            <Text>{network.EnableIPv6 ? "Enabled" : "Disabled"}</Text>
          </Group>
          {id && (
            <Group gap="xs">
              <Text c="dimmed">Id:</Text>
              <Text title={id} maw={150} className="text-ellipsis">
                {id}
              </Text>
            </Group>
          )}
        </>
      }
    >
      {containers.length > 0 && (
        <Section title="Containers" icon={<ICONS.Container size="1.3rem" />}>
          <DataTable
            tableKey="network-containers"
            data={containers}
            columns={[
              {
                accessorKey: "Name",
                header: ({ column }) => (
                  <SortableHeader column={column} title="Name" />
                ),
                cell: ({ row }) =>
                  row.original.Name ? (
                    <DockerResourceLink
                      type="Container"
                      serverId={serverId}
                      name={row.original.Name}
                    />
                  ) : (
                    "Unknown"
                  ),
              },
              {
                accessorKey: "IPv4Address",
                header: ({ column }) => (
                  <SortableHeader column={column} title="IPv4" />
                ),
                cell: ({ row }) => row.original.IPv4Address || "None",
              },
              {
                accessorKey: "IPv6Address",
                header: ({ column }) => (
                  <SortableHeader column={column} title="IPv6" />
                ),
                cell: ({ row }) => row.original.IPv6Address || "None",
              },
              {
                accessorKey: "MacAddress",
                header: ({ column }) => (
                  <SortableHeader column={column} title="Mac" />
                ),
                cell: ({ row }) => row.original.MacAddress || "None",
              },
            ]}
          />
        </Section>
      )}

      {/* TOP LEVEL NETWORK INFO */}
      <Section title="Details" icon={<ICONS.Info size="1.3rem" />}>
        <DataTable
          tableKey="network-info"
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
              accessorKey: "Attachable",
              header: "Attachable",
            },
            {
              accessorKey: "Internal",
              header: "Internal",
            },
          ]}
        />
        {network.Options && (
          <DockerOptions options={Object.entries(network.Options)} />
        )}
      </Section>

      {ipamConfig.length > 0 && (
        <Section title="IPAM" icon={<Waypoints size="1.3rem" />}>
          <DataTable
            tableKey="network-ipam"
            data={ipamConfig}
            columns={[
              {
                accessorKey: "Driver",
                header: "Driver",
              },
              {
                accessorKey: "Subnet",
                header: "Subnet",
              },
              {
                accessorKey: "Gateway",
                header: "Gateway",
              },
              {
                accessorKey: "IPRange",
                header: "IPRange",
              },
            ]}
          />
          {network.IPAM?.Options && (
            <DockerOptions options={Object.entries(network.IPAM.Options)} />
          )}
        </Section>
      )}

      <InspectSection json={network} showToggle />

      <DockerLabelsSection labels={network.Labels} />
    </ResourceSubPage>
  );
}
