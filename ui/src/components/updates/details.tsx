import { fmtOperation, fmtVersion } from "@/lib/formatting";
import { useRead } from "@/lib/hooks";
import { versionIsNone } from "@/lib/utils";
import UpdateLog from "@/components/update-log";
import {
  ActionIcon,
  Button,
  Code,
  Drawer,
  Group,
  Stack,
  Text,
} from "@mantine/core";
import ErrorBoundary from "@/components/error-boundary";
import UserName from "@/components/user-name";
import { ICONS } from "@/lib/icons";
import { Clock, Link2, SquarePen } from "lucide-react";
import { CopyButton, fmtDateWithMinutes, fmtDuration } from "mogh_ui";
import { Section } from "mogh_ui";
import { PlainDiff } from "@/components/plain-text";
import { LoadingScreen } from "mogh_ui";
import { atom, useAtom } from "jotai";
import HistoryTarget from "@/components/history-target";
import { To, useLocation, useNavigate } from "react-router-dom";

const updateDetailsAtom = atom<string>();

/** There is one update details modal mounted, just change the target update id */
export function useUpdateDetails() {
  const [updateId, setUpdateId] = useAtom(updateDetailsAtom);
  return {
    updateId,
    open: (updateId: string) => setUpdateId(updateId),
    close: () => setUpdateId(undefined),
  };
}

export default function UpdateDetails({
  updateId: __updateId,
}: {
  updateId?: string;
}) {
  const { updateId: _updateId, close } = useUpdateDetails();
  const updateId = __updateId ?? _updateId;
  // https://github.com/remix-run/react-router/discussions/9788#discussioncomment-4604278
  const navTo = (useLocation().key === "default" ? "/" : -1) as To;
  const nav = useNavigate();
  const onClose = __updateId ? () => nav(navTo) : close;
  return (
    <Drawer
      opened={!!updateId}
      onClose={onClose}
      styles={{
        content: {
          flex: "none",
          width: 1400,
          maxWidth: "calc(100vw - 2rem)",
          height: "fit-content",
        },
      }}
      withCloseButton={false}
    >
      {/* The drawer is mounted outside the page's boundary: an
          update failing to render must not unmount the app. */}
      {updateId && (
        <ErrorBoundary
          label="this update"
          resetKey={updateId}
          actions={
            <Button variant="outline" onClick={onClose}>
              Close
            </Button>
          }
        >
          <UpdateDetailsContent
            id={updateId}
            close={onClose}
            // On the standalone page the link navigates on its own,
            // in drawer mode the drawer must be dismissed as well.
            onNavigate={__updateId ? undefined : close}
          />
        </ErrorBoundary>
      )}
    </Drawer>
  );
}

export function UpdateDetailsContent({
  id,
  close: __close,
  onNavigate,
}: {
  id: string;
  close?: () => void;
  onNavigate?: () => void;
}) {
  const { close: _close } = useUpdateDetails();
  const close = __close ?? _close;
  // Each message about this Update invalidates it (lib/socket.tsx).
  const { data: update } = useRead("GetUpdate", { id });
  // Only the list has the name of a target which is gone.
  const listed = useRead(
    "ListUpdates",
    { query: { _id: { $oid: id } } },
    { enabled: !!update && update.target.type !== "System" },
  ).data?.updates[0];

  if (!update) {
    return <LoadingScreen mt="0" h="50vh" />;
  }

  return (
    <Stack gap="xl" m="md">
      {/** HEADER */}
      <Group justify="space-between" align="start" wrap="nowrap">
        <Text fz="h2">
          {fmtOperation(update.operation)}{" "}
          {!versionIsNone(update.version) && fmtVersion(update.version)}
          {update.no_op && (
            <Text span c="dimmed" fz="h4">
              {" "}
              no changes
            </Text>
          )}
        </Text>
        <ActionIcon
          size="lg"
          variant="filled"
          color="red"
          onClick={close}
          aria-label="Close"
        >
          <ICONS.Clear size="1.3rem" />
        </ActionIcon>
      </Group>

      {/** DETAILS */}
      <Stack gap="sm">
        <UserName userId={update.operator} iconSize="1.3rem" fz="md" />

        {/** RESOURCE / VERSION */}
        <Group>
          <HistoryTarget
            target={update.target}
            name={listed?.target_name}
            template={listed?.target_template}
            onClick={onNavigate}
          />

          {update.version && (
            <Group gap="xs" wrap="nowrap">
              <ICONS.Version size="1rem" />
              {fmtVersion(update.version)}
            </Group>
          )}
        </Group>

        {/** DATE / DURATION / COPY LINK */}
        <Group>
          <Group gap="xs" wrap="nowrap">
            <ICONS.Calendar size="1rem" />
            {fmtDateWithMinutes(new Date(update.start_ts))}
          </Group>
          <Group gap="xs" wrap="nowrap">
            <Clock size="1rem" />
            {update.end_ts
              ? fmtDuration(update.start_ts, update.end_ts)
              : "ongoing"}
          </Group>
          <CopyButton
            content={`${location.origin}/updates/${update._id?.$oid}`}
            icon={<Link2 size="1rem" />}
            label="shareable link"
          />
        </Group>
      </Stack>

      <Stack>
        {/** CONFIG CHANGE DIFF */}
        {update.prev_toml && update.current_toml && (
          <Section
            title="Changes Made"
            titleFz="h3"
            icon={<SquarePen size="1.2rem" />}
            withBorder
          >
            <PlainDiff
              original={update.prev_toml}
              modified={update.current_toml}
            />
          </Section>
        )}

        {/** LOGS */}
        {update?.logs.map((log, i) => (
          <Section
            key={i}
            title={log.stage}
            titleFz="h3"
            description={
              <Group c="dimmed" gap="xs">
                <Text>
                  Stage {i + 1} of {update.logs.length}
                </Text>
                <Text>|</Text>
                <Clock size="1rem" />
                {fmtDuration(log.start_ts, log.end_ts)}
              </Group>
            }
            gap="xs"
            withBorder
          >
            {log.command && (
              <Stack className="bordered-light" bdrs="md" p="md">
                <Text fw="bold">Command</Text>
                <Code
                  fz="sm"
                  mah={500}
                  style={{
                    overflowY: "auto",
                  }}
                >
                  {log.command}
                </Code>
              </Stack>
            )}
            {log.stdout && (
              <Stack className="bordered-light" bdrs="md" p="md">
                <Text fw="bold">Output</Text>
                <UpdateLog log={log.stdout} />
              </Stack>
            )}
            {log.stderr && (
              <Stack className="bordered-light" bdrs="md" p="md">
                {/* A command writes more than errors there. */}
                <Text fw="bold">{log.command ? "stderr" : "Errors"}</Text>
                <UpdateLog log={log.stderr} />
              </Stack>
            )}
          </Section>
        ))}
      </Stack>
    </Stack>
  );
}
