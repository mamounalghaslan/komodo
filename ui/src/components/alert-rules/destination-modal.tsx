import {
  sameServerFilter,
  serverFilter,
  ServerFilterMode,
  withServerFilter,
} from "@/lib/alert-destination";
import { requestErrorMessage, useRead, useWrite } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import {
  Button,
  Group,
  Modal,
  MultiSelect,
  PasswordInput,
  SegmentedControl,
  Select,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { Types } from "komodo_client";
import { ConfirmButton } from "mogh_ui";
import { useState } from "react";

type EndpointType = Types.AlerterEndpoint["type"];

export const DESTINATION_TYPES: {
  [type in EndpointType]: { label: string; placeholder: string };
} = {
  Slack: {
    label: "Slack",
    placeholder: "https://hooks.slack.com/services/...",
  },
  Discord: {
    label: "Discord",
    placeholder: "https://discord.com/api/webhooks/...",
  },
  Ntfy: { label: "ntfy", placeholder: "https://ntfy.sh/topic" },
  Pushover: {
    label: "Pushover",
    placeholder: "https://api.pushover.net/1/messages.json?token=...&user=...",
  },
  Custom: { label: "Web address", placeholder: "https://example.com/alerts" },
};

/** Adds a destination, or changes one. Mounted while it is open. */
export default function DestinationModal({
  alerter,
  taken,
  close,
}: {
  /** The one to change. */
  alerter?: Types.Alerter;
  /** The names of the others. */
  taken: string[];
  close: () => void;
}) {
  const id = alerter?._id?.$oid;
  const config = alerter?.config ?? {};
  const saved = config.endpoint;
  const savedFilter = serverFilter(config);

  const [name, setName] = useState(alerter?.name ?? "");
  // Changes before the dialog closes when only the renaming worked.
  const [savedName, setSavedName] = useState(alerter?.name);
  const [type, setType] = useState<EndpointType>(saved?.type ?? "Slack");
  const [url, setUrl] = useState(saved?.params.url ?? "");
  const [email, setEmail] = useState(
    saved?.type === "Ntfy" ? (saved.params.email ?? "") : "",
  );
  const [filter, setFilter] = useState(savedFilter);
  const [error, setError] = useState<string>();

  const servers = useRead("ListServers", { limit: 0 }).data ?? [];

  const { mutateAsync: create } = useWrite("CreateAlerter", {
    inlineError: true,
  });
  const { mutateAsync: rename } = useWrite("RenameAlerter", {
    inlineError: true,
  });
  const { mutateAsync: update } = useWrite("UpdateAlerter", {
    inlineError: true,
  });
  const { mutateAsync: remove, isPending: removing } = useWrite(
    "DeleteAlerter",
    { inlineError: true },
  );
  const [saving, setSaving] = useState(false);

  const endpoint = (): Types.AlerterEndpoint =>
    type === "Ntfy"
      ? {
          type,
          params: { url: url.trim(), email: email.trim() || undefined },
        }
      : { type, params: { url: url.trim() } };

  const filterChanged = !sameServerFilter(filter, savedFilter);
  const newName = name.trim();
  const problem = !newName
    ? "Give it a name."
    : taken.includes(newName)
      ? "This name is in use."
      : !url.trim()
        ? "Enter the web address to send to."
        : filterChanged && filter.mode !== "All" && !filter.servers.length
          ? "Choose at least one server."
          : undefined;

  const run = async (request: () => Promise<unknown>) => {
    setError(undefined);
    try {
      await request();
      close();
    } catch (e) {
      setError(requestErrorMessage(e));
    }
  };

  const save = async () => {
    if (problem || saving) return;
    setSaving(true);
    await run(async () => {
      const change = {
        endpoint: endpoint(),
        // Untouched, the lists stay as they are, with whatever they
        // name besides servers.
        ...(filterChanged ? withServerFilter(config, filter) : {}),
      };
      if (!id) {
        return await create({
          name: newName,
          config: { ...change, enabled: true },
        });
      }
      // First: the name is what Core may refuse.
      if (newName !== savedName) {
        await rename({ id, name: newName });
        setSavedName(newName);
      }
      await update({ id, config: change });
    });
    setSaving(false);
  };

  return (
    <Modal
      opened
      onClose={close}
      title={
        <Text size="lg">{id ? "Edit destination" : "Add destination"}</Text>
      }
      size="lg"
    >
      <Stack
        component="form"
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
      >
        <TextInput
          label="Name"
          placeholder="infra-alerts"
          value={name}
          onChange={(e) => setName(e.target.value)}
          data-autofocus
        />
        <Select
          label="Send to"
          value={type}
          onChange={(type) => type && setType(type as EndpointType)}
          data={Object.entries(DESTINATION_TYPES).map(([value, { label }]) => ({
            value,
            label,
          }))}
          allowDeselect={false}
        />
        <PasswordInput
          label="Web address"
          description="Whoever has it can post there, so it is hidden."
          placeholder={DESTINATION_TYPES[type].placeholder}
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          autoComplete="off"
        />
        {type === "Ntfy" && (
          <TextInput
            label="Email"
            description="Optional. ntfy also sends the alert there."
            value={email}
            onChange={(e) => setEmail(e.target.value)}
          />
        )}
        <Stack gap="xs">
          <Text size="sm" fw={500}>
            Servers
          </Text>
          <SegmentedControl
            value={filter.mode}
            onChange={(mode) =>
              setFilter((filter) => ({
                ...filter,
                mode: mode as ServerFilterMode,
              }))
            }
            data={
              [
                { value: "All", label: "All" },
                { value: "Only", label: "Only these" },
                { value: "Except", label: "All but these" },
              ] satisfies { value: ServerFilterMode; label: string }[]
            }
          />
          {filter.mode !== "All" && (
            <MultiSelect
              aria-label="Servers"
              placeholder={filter.servers.length ? undefined : "Choose servers"}
              value={filter.servers}
              onChange={(servers) =>
                setFilter((filter) => ({ ...filter, servers }))
              }
              data={[
                ...servers.map(({ id, name }) => ({ value: id, label: name })),
                // Still listed, so it can be taken out.
                ...filter.servers
                  .filter((id) => !servers.some((server) => server.id === id))
                  .map((id) => ({ value: id, label: "Deleted server" })),
              ]}
              searchable
            />
          )}
        </Stack>
        {error && (
          <Text c="red" role="alert">
            {error}
          </Text>
        )}
        <Group justify="space-between">
          {id ? (
            <ConfirmButton
              icon={<ICONS.Delete size="1rem" />}
              onClick={() => run(() => remove({ id }))}
              loading={removing}
              variant="outline"
              color="red"
              confirmProps={{ variant: "filled", color: "red" }}
            >
              Delete
            </ConfirmButton>
          ) : (
            <span />
          )}
          <Group>
            {problem && (
              <Text c="dimmed" size="sm">
                {problem}
              </Text>
            )}
            <Button
              type="submit"
              leftSection={<ICONS.Save size="1rem" />}
              disabled={!!problem}
              loading={saving}
            >
              Save
            </Button>
          </Group>
        </Group>
      </Stack>
    </Modal>
  );
}
