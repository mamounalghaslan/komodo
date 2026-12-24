import {
  agentConfigLines,
  agentEnvLines,
  agentInstallCommand,
  NewAgent,
} from "@/lib/agent-settings";
import { requestErrorMessage, useCanWrite, useWrite } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import {
  Button,
  Code,
  Group,
  Modal,
  SegmentedControl,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { useDisclosure } from "@mantine/hooks";
import { CopyButton, HoldOpen, RevealOnce, useHoldOpen } from "mogh_ui";
import { MoghAuth } from "tegu_client";
import { ReactNode, useEffect, useState } from "react";

/** A file, setting or command within a sentence. */
const Named = ({ children }: { children: string }) => (
  <Code p="0 4px" style={{ overflowWrap: "anywhere" }}>
    {children}
  </Code>
);

type InstallWay = "systemd" | "container" | "installed";

const INSTALL_WAYS: Record<
  InstallWay,
  {
    label: string;
    text: (agent: NewAgent) => string;
    /** Names the text in the message after copying it. */
    copies: string;
    /** Where the text goes. */
    before: ReactNode;
    /** Which line to take out once the server is listed. */
    keyLine: ReactNode;
  }
> = {
  systemd: {
    label: "systemd",
    text: agentInstallCommand,
    copies: "command",
    before: (
      <>
        Copy <Named>periphery</Named>, <Named>setup-periphery.py</Named> and{" "}
        <Named>periphery.config.toml</Named> to the server. Run this there as
        root, in the folder with the files. It asks for the key.
      </>
    ),
    keyLine: (
      <>
        <Named>onboarding_key</Named> out of{" "}
        <Named>/etc/tegu/periphery.config.toml</Named> (the installer names the
        folder)
      </>
    ),
  },
  container: {
    label: "Container",
    text: agentEnvLines,
    copies: "lines",
    before: (
      <>
        Put these lines into the agent's <Named>periphery.env</Named>, in place
        of the ones with the same names. Then start it.
      </>
    ),
    keyLine: (
      <>
        <Named>PERIPHERY_ONBOARDING_KEY</Named> out of{" "}
        <Named>periphery.env</Named>
      </>
    ),
  },
  installed: {
    label: "Already installed",
    text: agentConfigLines,
    copies: "lines",
    before: (
      <>
        The installer doesn't change the settings of an agent that is there
        already. Put these lines into its{" "}
        <Named>/etc/tegu/periphery.config.toml</Named> (in{" "}
        <Named>/etc/komodo</Named> if it came from Komodo 2.4), in place of the
        ones with the same names, also of one called{" "}
        <Named>core_addresses</Named>. With a setting in it twice, the agent
        doesn't start. Then run{" "}
        <Named>systemctl restart periphery</Named>.
      </>
    ),
    keyLine: (
      <>
        <Named>onboarding_key</Named> out of that file
      </>
    ),
  },
};

/**
 * What was typed, while the login is asked for again: creating a key
 * needs a recent one, and the login page is another page load.
 */
const DRAFT_KEY = "add-server-draft";

function savedDraft(): { name: string; address: string } | undefined {
  try {
    return JSON.parse(sessionStorage.getItem(DRAFT_KEY) ?? "") ?? undefined;
  } catch {
    return undefined;
  }
}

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
  const canWrite = useCanWrite();
  const [draft] = useState(savedDraft);
  const [opened, { open, close: _close }] = useDisclosure(!!draft);
  const [name, setName] = useState(draft?.name ?? "");
  const [address, setAddress] = useState(draft?.address ?? location.origin);
  // Taken up once.
  useEffect(() => sessionStorage.removeItem(DRAFT_KEY), []);
  const [key, setKey] = useState<string>();
  const [error, setError] = useState<string>();
  const { mutate, isPending } = useWrite("CreateOnboardingKey", {
    inlineError: true,
    onSuccess: ({ private_key }) => setKey(private_key),
    onError: (e) => {
      if (MoghAuth.isReauthenticationRequired(e)) {
        // On the way to the login page, and back here.
        sessionStorage.setItem(DRAFT_KEY, JSON.stringify({ name, address }));
      } else {
        setError(requestErrorMessage(e));
      }
    },
  });

  const [way, setWay] = useState<InstallWay>("systemd");

  // The key is shown once: a stray click or Escape must not lose it.
  const { held, setHeld } = useHoldOpen();

  const close = () => {
    setName("");
    setAddress(location.origin);
    setKey(undefined);
    setError(undefined);
    setWay("systemd");
    _close();
  };

  const newName = name.trim();
  const inUse = taken.includes(newName);
  const { copies, before, keyLine, text } = INSTALL_WAYS[way];
  const shown =
    key &&
    text({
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
              mutate({ name: newName });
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
              label="Tegu's address"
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
        {key && shown && (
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
                <SegmentedControl
                  aria-label="How the agent is installed"
                  value={way}
                  onChange={(way) => setWay(way as InstallWay)}
                  data={Object.entries(INSTALL_WAYS).map(
                    ([value, { label }]) => ({ value, label }),
                  )}
                />
                <Group justify="space-between" wrap="nowrap" align="start">
                  <Text miw={0}>{before}</Text>
                  <CopyButton content={shown} label={copies} />
                </Group>
                <Code block>{shown}</Code>
                <Text c="dimmed" size="sm">
                  The server is listed as soon as its agent has connected. Take
                  the line {keyLine} then.
                </Text>
              </Stack>
            </RevealOnce>
          </HoldOpen.Provider>
        )}
      </Modal>
      <Button
        leftSection={<ICONS.Create size="1rem" />}
        onClick={open}
        disabled={!canWrite}
      >
        Add server
      </Button>
    </>
  );
}
