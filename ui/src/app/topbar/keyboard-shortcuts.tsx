import {
  ActionIcon,
  Divider,
  Group,
  Kbd,
  Modal,
  SimpleGrid,
  Text,
} from "@mantine/core";
import { useDisclosure } from "@mantine/hooks";
import { Keyboard } from "lucide-react";
import { useShiftKeyListener } from "mogh_ui";
import { useNavigate } from "react-router-dom";

export default function KeyboardShortcuts() {
  const [opened, { open, close }] = useDisclosure();
  const nav = useNavigate();

  useShiftKeyListener("H", () => nav("/"));

  return (
    <>
      <Modal
        opened={opened}
        onClose={close}
        title={<Text size="xl">Keyboard Shortcuts</Text>}
        size="lg"
      >
        <SimpleGrid cols={2} p="md" bg="accent.1">
          <KeyboardShortcut label="Save" keys={["Ctrl / Cmd", "Enter"]} />
          <KeyboardShortcut label="Go to Dashboard" keys={["Shift", "H"]} />
          <KeyboardShortcut
            label="Search"
            keys={["Shift", "S"]}
            divider={false}
          />
        </SimpleGrid>
      </Modal>

      <ActionIcon
        size="xl"
        variant="subtle"
        c="inherit"
        visibleFrom="lg"
        onClick={open}
        aria-label="Keyboard shortcuts"
      >
        <Keyboard size="1.3rem" />
      </ActionIcon>
    </>
  );
}

function KeyboardShortcut({
  label,
  keys,
  divider = true,
}: {
  label: string;
  keys: string[];
  divider?: boolean;
}) {
  return (
    <>
      <Text>{label}</Text>
      <Group gap="xs">
        {keys.map((key) => (
          <Kbd key={key}>{key}</Kbd>
        ))}
      </Group>

      {divider && <Divider style={{ gridColumn: "1 / -1" }} />}
    </>
  );
}
