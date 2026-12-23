import { UsableResource } from "@/resources";
import { Group } from "@mantine/core";
import DeleteResource from "@/resources/delete";

export default function ResourceHeaderAction({
  type,
  id,
}: {
  type: UsableResource;
  id: string;
}) {
  return (
    <Group wrap="nowrap">
      <DeleteResource type={type} id={id} />
    </Group>
  );
}
