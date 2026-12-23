import { EntityHeader, EntityHeaderProps } from "mogh_ui";
import { UsableResource } from ".";
import { useInvalidate, usePermissions, useWrite } from "@/lib/hooks";
import { notifications } from "@mantine/notifications";
import ResourceHeaderAction from "./header-action";

export interface ResourceHeaderProps extends Omit<EntityHeaderProps, "action"> {
  type: UsableResource;
  id: string;
}

export default function ResourceHeader({
  type,
  id,
  ...props
}: ResourceHeaderProps) {
  const inv = useInvalidate();
  const { canWrite } = usePermissions({ type, id });
  const { mutateAsync: rename, isPending: renamePending } = useWrite(
    `Rename${type}`,
    {
      onSuccess: () => {
        inv([`List${type}s`], [`Get${type}`]);
        notifications.show({ message: "Renamed " + type, color: "green" });
      },
    },
  );
  return (
    <EntityHeader
      action={<ResourceHeaderAction type={type} id={id} />}
      // Without it the name isn't editable.
      onRename={canWrite ? (name) => rename({ id, name }) : undefined}
      renamePending={renamePending}
      {...props}
    />
  );
}
