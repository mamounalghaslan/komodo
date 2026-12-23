import { Box, Code, Stack, Text } from "@mantine/core";
import { CopyButton } from "mogh_ui";

/**
 * Read only text (an inspect, an alert's data) as it is formatted: it
 * can be selected, scrolled and copied. One text node, so a document of
 * thousands of lines doesn't freeze the page.
 */
export function PlainText({ text, label }: { text: string; label: string }) {
  return (
    <Box pos="relative">
      <Code
        block
        fz="sm"
        mah="75vh"
        // Focusable: the keyboard scrolls it too.
        tabIndex={0}
        aria-label={label}
        className="bordered-light"
        style={{ overflow: "auto" }}
      >
        {text}
      </Code>
      <Box pos="absolute" top={8} right={16}>
        <CopyButton content={text} label={label} />
      </Box>
    </Box>
  );
}

/** A changed value: what it was, and what it is. */
export function PlainDiff({
  original,
  modified,
}: {
  original: string;
  modified: string;
}) {
  return (
    <Stack gap="xs">
      <Text c="dimmed" size="sm">
        Before
      </Text>
      <PlainText text={original} label="previous value" />
      <Text c="dimmed" size="sm">
        After
      </Text>
      <PlainText text={modified} label="new value" />
    </Stack>
  );
}
