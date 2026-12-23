// What mogh_ui shows where it would load its Monaco editor (the changes
// in a config's Save dialog). vite.config.ts puts this file in the place
// of mogh_ui's `components/monaco/editor`, so Monaco isn't built.

import { PlainDiff, PlainText } from "@/components/plain-text";
import { listPerLine } from "@/lib/line-diff";
import { Text } from "@mantine/core";
import { MonacoDiffEditorProps, MonacoEditorProps } from "mogh_ui";

export function MonacoEditorImpl({ value = "", readOnly }: MonacoEditorProps) {
  // Nothing in the app edits in an editor, and there is none to edit in:
  // say so, rather than show a field nobody has tried.
  return (
    <>
      {!readOnly && (
        <Text c="red" role="alert">
          This text can't be edited here.
        </Text>
      )}
      <PlainText text={value} label="text" />
    </>
  );
}

export function MonacoDiffEditorImpl({
  original = "",
  modified = "",
}: MonacoDiffEditorProps) {
  return (
    <PlainDiff
      original={listPerLine(original)}
      modified={listPerLine(modified)}
    />
  );
}
