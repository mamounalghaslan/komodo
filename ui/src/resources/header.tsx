import { EntityHeader, EntityHeaderProps } from "mogh_ui";
import { Box } from "@mantine/core";
import { useInvalidate, useCanWrite, useWrite } from "@/lib/hooks";
import { notifications } from "@mantine/notifications";
import ResourceHeaderAction from "./header-action";

export interface ResourceHeaderProps extends Omit<EntityHeaderProps, "action"> {
  id: string;
}

export default function ResourceHeader({ id, ...props }: ResourceHeaderProps) {
  const inv = useInvalidate();
  const canWrite = useCanWrite();
  const { mutateAsync: rename, isPending: renamePending } = useWrite(
    "RenameServer",
    {
      onSuccess: () => {
        inv(["ListServers"], ["GetServer"]);
        notifications.show({ message: "Renamed Server", color: "green" });
      },
    },
  );
  return (
    <Box className="long-names">
      <EntityHeader
        action={<ResourceHeaderAction id={id} />}
        // Without it the name isn't editable.
        onRename={canWrite ? (name) => rename({ id, name }) : undefined}
        renamePending={renamePending}
        {...props}
      />
    </Box>
  );
}
