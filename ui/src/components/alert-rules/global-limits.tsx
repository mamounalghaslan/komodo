import { draftLimits, LimitsDraft, Percent } from "@/components/disk-rule";
import {
  requestErrorMessage,
  useCanManage,
  useRead,
  useWrite,
} from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Button, Group, Text } from "@mantine/core";
import { Section } from "mogh_ui";
import { useState } from "react";

/** The limits of every server without a rule of its own. */
export default function GlobalLimits() {
  const canManage = useCanManage();
  const saved = useRead("GetMonitorSettings", {}).data?.disk;
  // Only while it differs from what is saved: the saved limits, which
  // may change elsewhere, show otherwise.
  const [draft, setDraft] = useState<LimitsDraft>();
  const [error, setError] = useState<string>();
  const { mutate, isPending } = useWrite("UpdateDiskLimits", {
    inlineError: true,
    onSuccess: () => setDraft(undefined),
    onError: (e) => setError(requestErrorMessage(e)),
  });

  const shown = draft ?? saved;
  const edit = (change: Partial<LimitsDraft>) => {
    if (!shown) return;
    setError(undefined);
    setDraft({ ...shown, ...change });
  };
  const save = () => {
    if (!draft || isPending) return;
    setError(undefined);
    mutate(draftLimits(draft));
  };

  return (
    <Section
      withBorder
      title="All servers"
      titleFz="h3"
      icon={<ICONS.Disk size="1.2rem" />}
      description="Applies to every disk on every server that has no rule of its own."
    >
      {shown && (
        <Group align="end">
          <Percent
            label="Warn above"
            value={shown.warning}
            onChange={(warning) => edit({ warning })}
            onEnter={save}
            disabled={!canManage}
          />
          <Percent
            label="Critical above"
            value={shown.critical}
            onChange={(critical) => edit({ critical })}
            onEnter={save}
            disabled={!canManage}
          />
          <Button
            onClick={save}
            loading={isPending}
            disabled={!canManage || !draft}
            leftSection={<ICONS.Save size="1rem" />}
          >
            Save
          </Button>
        </Group>
      )}
      {error && (
        <Text c="red" role="alert">
          {error}
        </Text>
      )}
    </Section>
  );
}
