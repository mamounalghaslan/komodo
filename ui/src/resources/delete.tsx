import { useNavigate } from "react-router-dom";
import { useCanWrite, useRead, useWrite } from "@/lib/hooks";
import { ConfirmModal } from "mogh_ui";
import { ICONS } from "@/lib/icons";
import { ButtonProps, Stack, Text } from "@mantine/core";

export default function DeleteResource({ id }: { id: string }) {
  const nav = useNavigate();
  const canWrite = useCanWrite();
  const resource = useRead("GetServer", { server: id }).data;
  const { mutateAsync, isPending } = useWrite("DeleteServer", {
    onSuccess: () => nav("/"),
  });

  if (!resource || !canWrite) return null;

  return (
    <ConfirmModal
      title={
        <>
          Confirm <b>Delete</b>
        </>
      }
      confirmButtonContent="Delete"
      icon={<ICONS.Delete size="1rem" />}
      targetNoIcon
      // ButtonProps has no aria attributes, the Button passes them on.
      targetProps={
        { w: "fit", px: "xs", "aria-label": "Delete server" } as ButtonProps
      }
      topAdditonal={
        <Stack gap="xs">
          <Text>
            <b>This goes:</b> the server's entry here, with its settings, disk
            rule, maintenance windows and links. Its open alerts are closed, and
            it is taken out of the alert destinations: one that was only for
            this server is switched off.
          </Text>
          <Text>
            <b>This stays:</b> everything on the server itself, its containers,
            images, volumes and the agent, which keeps running until you stop it
            there. The past alerts and updates stay in their lists. Its
            statistics and disk scans stay in the database, but can no longer be
            seen here.
          </Text>
        </Stack>
      }
      confirmText={resource.name}
      onConfirm={() => mutateAsync({ id })}
      loading={isPending}
      confirmProps={{ variant: "filled", color: "red" }}
    >
      <ICONS.Delete size="1.3rem" />
    </ConfirmModal>
  );
}
