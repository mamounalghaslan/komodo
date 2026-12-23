// What mogh_ui shows where it would load its Monaco editor (the changes
// in a config's Save dialog). vite.config.ts puts this file in the place
// of mogh_ui's `components/monaco/editor`, so Monaco isn't built.

import { PlainDiff, PlainText } from "@/components/plain-text";
import { Textarea } from "@mantine/core";

export function MonacoEditorImpl({
  value = "",
  onValueChange,
  readOnly,
}: {
  value?: string;
  onValueChange?: (value: string) => void;
  readOnly?: boolean;
}) {
  return readOnly ? (
    <PlainText text={value} label="text" />
  ) : (
    <Textarea
      value={value}
      onChange={(e) => onValueChange?.(e.target.value)}
      autosize
      minRows={4}
      maxRows={30}
    />
  );
}

export function MonacoDiffEditorImpl({
  original = "",
  modified = "",
}: {
  original?: string;
  modified?: string;
}) {
  return <PlainDiff original={original} modified={modified} />;
}
