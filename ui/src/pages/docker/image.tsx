import ContainersSection from "@/components/docker/containers-section";
import DockerLabelsSection from "@/components/docker/labels-section";
import DockerMissing from "@/components/docker/missing";
import InspectSection from "@/components/inspect-section";
import { fmtBytes } from "@/lib/disk";
import { useRead, useSetTitle } from "@/lib/hooks";
import { useServer } from "@/resources/server";
import ResourceSubPage from "@/resources/sub-page";
import { ICONS } from "@/lib/icons";
import { fmtDateWithMinutes } from "mogh_ui";
import { DataTable } from "mogh_ui";
import { PageGuard } from "mogh_ui";
import { Section } from "mogh_ui";
import { ShowHideButton } from "mogh_ui";
import { Box, Center, Group, Text } from "@mantine/core";
import { useState } from "react";
import { useParams } from "react-router-dom";

export default function Image() {
  const { type, id, image } = useParams() as {
    type: string;
    id: string;
    image: string;
  };
  if (type !== "servers") {
    return (
      <Center h="50vh">
        <Text>This resource type does not have any images.</Text>
      </Center>
    );
  }
  return <ImageInner serverId={id} imageName={image} />;
}

function ImageInner({
  serverId,
  imageName,
}: {
  serverId: string;
  imageName: string;
}) {
  const [showHistory, setShowHistory] = useState(false);
  const server = useServer(serverId);
  useSetTitle(`${server?.name} | Image | ${imageName}`);

  const {
    data: image,
    isPending,
    error,
  } = useRead("InspectImage", { server: serverId, image: imageName });

  const imageId = image?.Id;
  const containers = useRead(
    "ListContainers",
    {
      server: serverId,
    },
    { refetchInterval: 10_000 },
  ).data?.filter((container) =>
    !imageId ? false : container.image_id === imageId,
  );

  const history = useRead("ListImageHistory", {
    server: serverId,
    image: imageName,
  }).data;

  const unused = containers && containers.length === 0 ? true : false;
  const intention = unused ? "Critical" : "Good";

  const details = {
    Architecture: image?.Architecture,
    Os: image?.Os,
    Size: image?.Size,
  };

  if (error) {
    return (
      <DockerMissing
        type="Image"
        serverId={serverId}
        name={imageName}
        error={error}
      />
    );
  }

  return (
    <PageGuard isPending={isPending}>
      {image && (
        <ResourceSubPage
          entityTypeName="Image"
          serverId={serverId}
          name={imageName}
          icon={ICONS.Image}
          intent={intention}
          state={unused ? "No containers" : "Has containers"}
          info={
            imageId && (
              <Group gap="xs">
                <Text>Id:</Text>
                <Text title={imageId} maw={150} className="text-ellipsis">
                  {imageId}
                </Text>
              </Group>
            )
          }
        >
          {containers && containers.length > 0 && (
            <ContainersSection serverId={serverId} containers={containers} />
          )}

          {/* TOP LEVEL IMAGE INFO */}
          <Section title="Details" icon={<ICONS.Info size="1.3rem" />}>
            <DataTable
              tableKey="image-info"
              data={[details]}
              columns={[
                {
                  accessorKey: "Architecture",
                  header: "Architecture",
                },
                {
                  accessorKey: "Os",
                  header: "Os",
                },
                {
                  accessorKey: "Size",
                  header: "Size",
                  cell: ({ row }) =>
                    row.original.Size
                      ? fmtBytes(row.original.Size)
                      : "Unknown",
                },
              ]}
            />
          </Section>

          {history && history.length > 0 && (
            <Section
              title="History"
              icon={<ICONS.History size="1.3rem" />}
              titleRight={
                <Box pl="md">
                  <ShowHideButton show={showHistory} setShow={setShowHistory} />
                </Box>
              }
            >
              {showHistory && (
                <DataTable
                  tableKey="image-history"
                  data={history.toReversed()}
                  columns={[
                    {
                      accessorKey: "CreatedBy",
                      header: "Created By",
                    },
                    {
                      accessorKey: "Created",
                      header: "Timestamp",
                      cell: ({ row }) =>
                        fmtDateWithMinutes(
                          new Date(row.original.Created * 1000),
                        ),
                    },
                  ]}
                />
              )}
            </Section>
          )}

          <InspectSection json={image} showToggle />

          <DockerLabelsSection labels={image.Config?.Labels} />
        </ResourceSubPage>
      )}
    </PageGuard>
  );
}
