import { Box, Code, Stack, Text } from "@mantine/core";
import { CopyButton } from "mogh_ui";
import { ReactNode, useMemo } from "react";
import { diffLines, lineRuns } from "@/lib/line-diff";
import classes from "./plain-text.module.scss";

/**
 * Read only text (an inspect, an alert's data) as it is formatted: it
 * can be selected, scrolled and copied. One text node, so a document of
 * thousands of lines doesn't freeze the page.
 */
export function PlainText({
  text,
  label,
  children = text,
}: {
  /** What the copy button copies. */
  text: string;
  label: string;
  /** How it is shown, the text as it is by default. */
  children?: ReactNode;
}) {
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
        {children}
      </Code>
      <Box pos="absolute" top={8} right={16}>
        <CopyButton content={text} label={label} />
      </Box>
    </Box>
  );
}

/**
 * A changed value: what it was, and what it is, with the lines which
 * differ marked.
 */
export function PlainDiff({
  original,
  modified,
}: {
  original: string;
  modified: string;
}) {
  const [before, after] = useMemo(() => {
    const a = original.split("\n");
    const b = modified.split("\n");
    const { removed, added } = diffLines(a, b);
    return [lineRuns(a, removed), lineRuns(b, added)];
  }, [original, modified]);
  return (
    <Stack gap="xs">
      <Text c="dimmed" size="sm">
        Before
      </Text>
      <PlainText text={original} label="previous value">
        <Lines runs={before} mark="del" sign="-" />
      </PlainText>
      <Text c="dimmed" size="sm">
        After
      </Text>
      <PlainText text={modified} label="new value">
        <Lines runs={after} mark="ins" sign="+" />
      </PlainText>
    </Stack>
  );
}

/** One element per run of lines, not per line: it stays quick. */
function Lines({
  runs,
  mark: Mark,
  sign,
}: {
  runs: ReturnType<typeof lineRuns>;
  mark: "del" | "ins";
  sign: string;
}) {
  return (
    <div className={classes.lines}>
      {runs.map((run, i) => {
        // The last line break keeps an empty line's height.
        const text = run.lines.join("\n") + "\n";
        return run.changed ? (
          <Mark key={i} data-signs={run.lines.map(() => sign).join("\n")}>
            {text}
          </Mark>
        ) : (
          <span key={i}>{text}</span>
        );
      })}
    </div>
  );
}
