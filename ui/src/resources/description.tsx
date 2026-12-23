import { useInvalidate, useCanWrite, useRead, useWrite } from "@/lib/hooks";
import { notifications } from "@mantine/notifications";
import { TextUpdateModal } from "mogh_ui";
import { Button, Text } from "@mantine/core";

export default function ResourceDescription({ id }: { id: string }) {
  const canWrite = useCanWrite();
  const inv = useInvalidate();
  const resource = useRead("GetServer", { server: id }).data;

  const { mutate: updateDescription } = useWrite("UpdateResourceMeta", {
    onSuccess: () => {
      inv(["GetServer"]);
      notifications.show({
        message: `Updated description on Server '${resource?.name}'`,
      });
    },
  });

  return (
    <TextUpdateModal
      title="Update Server Description"
      placeholder="Set Description"
      value={resource?.description}
      onUpdate={(description) =>
        updateDescription({ target: { type: "Server", id }, description })
      }
      disabled={!canWrite}
      target={(open) => (
        <Button
          variant="transparent"
          c="dimmed"
          p="md"
          className="bordered-light"
          bdrs="md"
          w="100%"
          h="100%"
          justify="start"
          styles={{
            label: {
              height: "fit-content",
              color: "var(--mantine-color-dimmed-0)",
            },
            inner: { alignItems: "start" },
          }}
          onClick={open}
        >
          <Text
            className="text-ellipsis"
            maw={{ base: 350, md: 600, xl2: 750, xl3: 900, xl4: 1050 }}
          >
            {resource?.description?.split("\n")[0] || "Set Description"}
          </Text>
        </Button>
      )}
    />
  );
}
