import { useNavigate } from "react-router-dom";
import { useCanWrite, useRead, useWrite } from "@/lib/hooks";
import { ConfirmModal } from "mogh_ui";
import { ICONS } from "@/lib/icons";

export default function DeleteResource({ id }: { id: string }) {
  const nav = useNavigate();
  const canWrite = useCanWrite();
  const resource = useRead("GetServer", { server: id }).data;
  const { mutateAsync, isPending } = useWrite("DeleteServer", {
    onSuccess: () => nav("/servers"),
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
      targetProps={{ w: "fit", px: "xs" }}
      confirmText={resource.name}
      onConfirm={() => mutateAsync({ id })}
      loading={isPending}
      confirmProps={{ variant: "filled", color: "red" }}
    >
      <ICONS.Delete size="1.3rem" />
    </ConfirmModal>
  );
}
