import { Group } from "@mantine/core";
import DeleteResource from "@/resources/delete";

export default function ResourceHeaderAction({ id }: { id: string }) {
  return (
    <Group wrap="nowrap">
      <DeleteResource id={id} />
    </Group>
  );
}
