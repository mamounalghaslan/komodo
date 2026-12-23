import { serverFilter, withDiskAlerts } from "@/lib/alert-destination";
import {
  requestErrorMessage,
  useCanManage,
  useExecute,
  useRead,
  useWrite,
  waitForUpdate,
} from "@/lib/hooks";
import { DISK_ALERT } from "@/lib/alert-kinds";
import { ICONS } from "@/lib/icons";
import { useUpdateDetails } from "@/components/updates/details";
import {
  ActionIcon,
  Badge,
  Button,
  Group,
  Stack,
  Switch,
  Text,
} from "@mantine/core";
import { notifications } from "@mantine/notifications";
import { Types } from "komodo_client";
import { Section } from "mogh_ui";
import { useState } from "react";
import DestinationModal, { DESTINATION_TYPES } from "./destination-modal";

/** Where alerts are sent. Core calls them Alerters. */
export default function AlertDestinations() {
  const canManage = useCanManage();
  const alerters = useRead("ListFullAlerters", { limit: 0 }).data;
  // The destination in the dialog, `null` for a new one.
  const [editing, setEditing] = useState<Types.Alerter | null>();
  return (
    <Section
      withBorder
      title="Send to"
      titleFz="h3"
      icon={<ICONS.Alerter size="1.2rem" />}
      titleRight={
        <Button
          ml="md"
          size="xs"
          leftSection={<ICONS.Create size="1rem" />}
          onClick={() => setEditing(null)}
          disabled={!canManage}
        >
          Add
        </Button>
      }
      description="Slack, Discord, ntfy, Pushover, or any web address."
    >
      {alerters?.length === 0 && (
        <Text>
          Alerts are only shown here in Komodo until you add a destination.
        </Text>
      )}
      <Stack gap="sm">
        {alerters?.map((alerter) => (
          <Destination
            key={alerter._id?.$oid}
            alerter={alerter}
            edit={() => setEditing(alerter)}
          />
        ))}
      </Stack>
      {editing !== undefined && (
        <DestinationModal
          alerter={editing ?? undefined}
          taken={alerters?.map(({ name }) => name) ?? []}
          close={() => setEditing(undefined)}
        />
      )}
    </Section>
  );
}

function Destination({
  alerter,
  edit,
}: {
  alerter: Types.Alerter;
  edit: () => void;
}) {
  const id = alerter._id?.$oid ?? "";
  const config = alerter.config ?? {};
  const canManage = useCanManage();
  const { mutate: update, isPending: updating } = useWrite("UpdateAlerter");
  return (
    <Group justify="space-between" className="bordered-light" bdrs="md" p="md">
      <Group>
        <Badge size="lg">
          {DESTINATION_TYPES[config.endpoint?.type ?? "Custom"].label}
        </Badge>
        <Text>{alerter.name}</Text>
        <Text c="dimmed" size="sm">
          <Summary config={config} />
        </Text>
      </Group>
      <Group>
        <TestButton id={id} />
        <ActionIcon
          onClick={edit}
          disabled={!canManage}
          aria-label={`Edit ${alerter.name}`}
        >
          <ICONS.Edit size="1rem" />
        </ActionIcon>
        <Switch
          checked={!!config.enabled}
          onChange={(e) => {
            const enabled = e.currentTarget.checked;
            update({
              id,
              config: enabled
                ? { enabled, alert_types: withDiskAlerts(config.alert_types) }
                : { enabled },
            });
          }}
          disabled={!canManage || updating}
          aria-label={`Send to ${alerter.name}`}
        />
      </Group>
    </Group>
  );
}

/** What is sent to a destination, in words. */
function Summary({ config }: { config: Partial<Types.AlerterConfig> }) {
  const servers = useRead("ListServers", { limit: 0 }).data;
  if (config.alert_types?.length && !config.alert_types.includes(DISK_ALERT)) {
    return "Was for other kinds of alerts. Switch it on to send disk alerts.";
  }
  const filter = serverFilter(config);
  if (filter.mode === "All") return "Warnings and critical, all servers";
  if (!servers) return null;
  const names = filter.servers.map(
    (id) =>
      servers.find((server) => server.id === id)?.name ?? "a deleted server",
  );
  if (filter.mode === "Except") {
    return `Warnings and critical, all servers but ${names.join(", ")}`;
  }
  return names.length
    ? `Warnings and critical, only ${names.join(", ")}`
    : "No server chosen, nothing is sent";
}

function TestButton({ id }: { id: string }) {
  const { open: openUpdate } = useUpdateDetails();
  const { mutateAsync } = useExecute("TestAlerter");
  const [testing, setTesting] = useState(false);
  const test = async () => {
    setTesting(true);
    try {
      const started = await mutateAsync({ alerter: id }).catch(() => undefined);
      // Shown as failed already.
      if (!started) return;
      const update = await waitForUpdate(started);
      // Its log says why. That it worked is notified like any Update.
      if (!update.success && update._id?.$oid) openUpdate(update._id.$oid);
    } catch (e) {
      notifications.show({ message: requestErrorMessage(e), color: "red" });
    } finally {
      setTesting(false);
    }
  };
  return (
    <Button size="xs" onClick={test} loading={testing}>
      Send a test
    </Button>
  );
}
