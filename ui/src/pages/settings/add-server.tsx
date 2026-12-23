import { agentSettings } from "@/lib/agent-settings";
import { expiresAt } from "@/lib/expiry";
import { requestErrorMessage, useCanManage, useWrite } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import {
  Button,
  Code,
  Group,
  Modal,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { useDisclosure } from "@mantine/hooks";
import { CopyButton, HoldOpen, RevealOnce, useHoldOpen } from "mogh_ui";
import { useState } from "react";

/**
 * Makes the key a new server's agent logs in with the first time. The
 * server shows up once its agent has connected.
 */
export default function AddServer({
  taken,
}: {
  /** The names of the servers there are. */
  taken: string[];
}) {
  const canManage = useCanManage();
  const [opened, { open, close: _close }] = useDisclosure();
  const [name, setName] = useState("");
  const [address, setAddress] = useState(location.origin);
  const [key, setKey] = useState<string>();
  const [error, setError] = useState<string>();
  const { mutate, isPending } = useWrite("CreateOnboardingKey", {
    inlineError: true,
    onSuccess: ({ private_key }) => setKey(private_key),
    onError: (e) => setError(requestErrorMessage(e)),
  });

  // The key is shown once: a stray click or Escape must not lose it.
  const { held, setHeld } = useHoldOpen();

  const close = () => {
    setName("");
    setAddress(location.origin);
    setKey(undefined);
    setError(undefined);
    _close();
  };

  const newName = name.trim();
  const inUse = taken.includes(newName);
  const settings =
    key &&
    agentSettings({
      coreAddress: address.trim(),
      name: newName,
      onboardingKey: key,
    });

  return (
    <>
      <Modal
        opened={opened}
        onClose={close}
        closeOnClickOutside={!held}
        closeOnEscape={!held}
        withCloseButton={!held}
        title={<Text size="lg">{key ? `Add ${newName}` : "Add server"}</Text>}
        size="xl"
      >
        {!key && (
          <Stack
            component="form"
            onSubmit={(e) => {
              e.preventDefault();
              if (!newName || inUse || isPending) return;
              setError(undefined);
              // The key works for a day.
              mutate({ name: newName, expires: expiresAt(1) });
            }}
          >
            <TextInput
              label="Name"
              description="What the server is called here."
              placeholder="h100-04"
              value={name}
              onChange={(e) => setName(e.target.value)}
              error={inUse && "There is a server with this name."}
              data-autofocus
            />
            <TextInput
              label="Komodo's address"
              description="As the new server reaches it."
              value={address}
              onChange={(e) => setAddress(e.target.value)}
            />
            {error && (
              <Text c="red" role="alert">
                {error}
              </Text>
            )}
            <Group justify="end">
              <Button
                type="submit"
                leftSection={<ICONS.Key size="1rem" />}
                disabled={!newName || inUse || !address.trim()}
                loading={isPending}
              >
                Create key
              </Button>
            </Group>
          </Stack>
        )}
        {key && settings && (
          <HoldOpen.Provider value={setHeld}>
            <RevealOnce
              confirmSaved
              message={
                <>
                  The key works for 24 hours. <b>It won't be shown again.</b>
                </>
              }
              values={[
                { label: "Onboarding key", value: key, monospace: true },
              ]}
              onDone={close}
            >
              <Stack gap="xs">
                <Group justify="space-between">
                  <Text>
                    Install the agent on the server, and put this in its{" "}
                    <Code>periphery.config.toml</Code>
                  </Text>
                  <CopyButton content={settings} label="agent settings" />
                </Group>
                <Code block>{settings}</Code>
                <Text c="dimmed" size="sm">
                  The server is listed as soon as its agent has connected. Take
                  the key out of the file then.
                </Text>
              </Stack>
            </RevealOnce>
          </HoldOpen.Provider>
        )}
      </Modal>
      <Button
        leftSection={<ICONS.Create size="1rem" />}
        onClick={open}
        disabled={!canManage}
      >
        Add server
      </Button>
    </>
  );
}
