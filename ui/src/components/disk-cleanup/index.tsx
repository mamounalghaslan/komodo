import {
  CleanupOutcome,
  cleanupResult,
  cleanupTitle,
  DiskItemGroup,
  fmtBytes,
  groupItems,
  isOutdated,
  isRefusal,
  isUnknown,
  lostForGood,
  mayFreeLess,
  ServerCleanup,
} from "@/lib/disk";
import { useRefreshScans } from "@/lib/disk-scan";
import {
  requestErrorMessage,
  useExecute,
  useRead,
  waitForUpdate,
} from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { useUpdateDetails } from "@/components/updates/details";
import {
  Anchor,
  Button,
  Group,
  List,
  Loader,
  Modal,
  ScrollArea,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { Types } from "komodo_client";
import { ReactNode, useState } from "react";
import { Risk } from "./item";

export interface DiskCleanupProps {
  /**
   * What to delete, as it was when the dialog opened. Exactly this is
   * listed, and exactly this is sent, whatever changes meanwhile.
   */
  plan: ServerCleanup[];
  close: () => void;
  /** Called when a server began to delete. */
  onStarted?: () => void;
  /** Shown above the list. */
  note?: ReactNode;
  /** The title while the plan is empty. */
  emptyTitle?: string;
}

/**
 * Lists what goes, asks for a confirmation, deletes it, and tells what
 * happened to each item. Mounted while it is open.
 */
export default function DiskCleanup({
  plan,
  close,
  onStarted,
  note,
  emptyTitle,
}: DiskCleanupProps) {
  const { mutateAsync } = useExecute("CleanDisk", { inlineError: true });
  const refreshScans = useRefreshScans();
  // By server id. Undefined until it is confirmed.
  const [outcomes, setOutcomes] = useState<Record<string, CleanupOutcome>>();

  const clean = async ({ server_id, scan_id, items }: ServerCleanup) => {
    const outcome: CleanupOutcome = {};
    let started = false;
    try {
      const update = await mutateAsync({
        server: server_id,
        scan_id,
        items: items.map(({ kind, id }) => ({ kind, id })),
      });
      started = true;
      onStarted?.();
      outcome.update_id = update._id?.$oid;
      outcome.result = cleanupResult(await waitForUpdate(update));
    } catch (e) {
      outcome.error = requestErrorMessage(e);
      outcome.unknown = started || !isRefusal(e);
    }
    refreshScans();
    setOutcomes((outcomes) => ({ ...outcomes, [server_id]: outcome }));
  };

  if (outcomes) {
    return <Cleaning plan={plan} outcomes={outcomes} close={close} />;
  }
  return (
    <Confirm
      plan={plan}
      close={close}
      note={note}
      emptyTitle={emptyTitle}
      confirm={() => {
        setOutcomes({});
        plan.forEach(clean);
      }}
    />
  );
}

const sum = (items: Types.DiskItem[]) =>
  items.reduce((sum, item) => sum + (item.bytes ?? 0), 0);

function Confirm({
  plan,
  close,
  note,
  emptyTitle = "Nothing to delete",
  confirm,
}: Omit<DiskCleanupProps, "onStarted"> & { confirm: () => void }) {
  const [text, setText] = useState("");
  const scans = useRead("ListLatestDiskScans", {}).data;
  const items = plan.flatMap(({ items }) => items);
  const chosen = rowsOf(plan, ({ items, added }) =>
    items.filter((item) => !added.includes(item)),
  );
  const added = rowsOf(plan, ({ added }) => added);
  const outdated = !!scans && isOutdated(plan, scans);
  const warnings = lostForGood(items);
  const upTo = mayFreeLess(plan);
  const ready =
    items.length > 0 && !outdated && (!warnings.length || text === "delete");
  return (
    <Modal
      opened
      onClose={close}
      size="lg"
      title={
        <Text fz="h3">
          {items.length
            ? `Delete ${upTo ? "up to " : ""}${fmtBytes(sum(items))}?`
            : emptyTitle}
        </Text>
      }
    >
      <Stack
        component="form"
        onSubmit={(e) => {
          e.preventDefault();
          if (ready) confirm();
        }}
      >
        {note}
        {items.length > 0 && (
          <ScrollArea.Autosize mah="50vh">
            <Stack>
              <Rows rows={chosen} />
              {added.length > 0 && (
                <>
                  <Text>
                    These stopped containers go too, as Docker keeps a selected
                    image for them:
                  </Text>
                  <Rows rows={added} />
                </>
              )}
            </Stack>
          </ScrollArea.Autosize>
        )}
        {upTo && (
          <Text c="dimmed" size="sm">
            It can be less for images: what the build cache also uses of them is
            only freed when you delete the build cache too.
          </Text>
        )}
        {items.some(({ kind }) => kind === Types.DiskItemKind.BuildCache) && (
          <Text c="dimmed" size="sm">
            Of the build cache, everything goes that no build is using then:
            also what was added since the scan, and the downloads that builds
            keep in cache mounts. The next builds take longer.
          </Text>
        )}
        {outdated && (
          <Text c="red" role="alert">
            Something changed since you selected: there is a newer scan, or an
            item is gone. Close this and select again.
          </Text>
        )}
        {warnings.length > 0 && !outdated && (
          <TextInput
            label={`${warnings.join(" ")} Type "delete" to confirm.`}
            value={text}
            onChange={(e) => setText(e.currentTarget.value)}
            autoComplete="off"
          />
        )}
        {items.length > 0 && (
          <Text c="dimmed" size="sm">
            Each item is checked again first. One that came back into use since
            the scan is skipped. The result is logged in Updates.
          </Text>
        )}
        <Group justify="end">
          <Button variant="default" onClick={close}>
            Cancel
          </Button>
          {items.length > 0 && (
            <Button
              type="submit"
              color="red"
              variant="filled"
              disabled={!ready}
            >
              Delete
            </Button>
          )}
        </Group>
      </Stack>
    </Modal>
  );
}

/** A part of the plan's items, as rows like those of the page. */
function rowsOf(
  plan: ServerCleanup[],
  part: (cleanup: ServerCleanup) => Types.DiskItem[],
) {
  return groupItems(
    plan.map((cleanup) => ({
      _id: { $oid: cleanup.scan_id },
      server_id: cleanup.server_id,
      server_name: cleanup.server_name,
      started_at: 0,
      items: part(cleanup),
    })),
  );
}

function Rows({ rows }: { rows: DiskItemGroup[] }) {
  return (
    <List spacing="xs">
      {rows.map((row) => (
        <List.Item key={row.id}>
          <Group gap="xs">
            <Text style={{ overflowWrap: "anywhere" }}>{row.name}</Text>
            {row.count > 1 && (
              <Text c="dimmed" size="sm">
                ×{row.count}
              </Text>
            )}
            <Text c="dimmed" size="sm">
              {row.server_name}, {fmtBytes(row.bytes)}
            </Text>
            <Risk item={row.items[0]} />
          </Group>
          <Members row={row} />
        </List.Item>
      ))}
    </List>
  );
}

/** All that a row stands for, when its name doesn't say it. */
function Members({ row }: { row: DiskItemGroup }) {
  const [item] = row.items;
  const names = row.items.map(({ name, id }) => name || id);
  const text =
    names.length > 1 || names[0] !== row.name
      ? names.join(", ")
      : (item.tags?.length ?? 0) > 1
        ? `All its tags: ${item.tags?.join(", ")}`
        : undefined;
  if (!text) return null;
  return (
    <Text c="dimmed" size="sm" style={{ overflowWrap: "anywhere" }}>
      {text}
    </Text>
  );
}

function Cleaning({
  plan,
  outcomes,
  close,
}: {
  plan: ServerCleanup[];
  outcomes: Record<string, CleanupOutcome>;
  close: () => void;
}) {
  const running = plan.some(({ server_id }) => !outcomes[server_id]);
  return (
    <Modal
      opened
      onClose={close}
      size="lg"
      title={
        <Text fz="h3">
          {running
            ? "Deleting"
            : cleanupTitle(plan.map(({ server_id }) => outcomes[server_id]))}
        </Text>
      }
    >
      <Stack>
        <ScrollArea.Autosize mah="60vh">
          <Stack gap="lg">
            {plan.map((cleanup) => (
              <ServerOutcome
                key={cleanup.server_id}
                cleanup={cleanup}
                outcome={outcomes[cleanup.server_id]}
                close={close}
              />
            ))}
          </Stack>
        </ScrollArea.Autosize>
        {running && (
          <Text c="dimmed" size="sm">
            You can close this: it goes on, and the result is in Updates.
          </Text>
        )}
        <Group justify="end">
          <Button variant="default" onClick={close}>
            Close
          </Button>
        </Group>
      </Stack>
    </Modal>
  );
}

function ServerOutcome({
  cleanup: { server_name, items },
  outcome,
  close,
}: {
  cleanup: ServerCleanup;
  /** Undefined while it runs. */
  outcome: CleanupOutcome | undefined;
  close: () => void;
}) {
  const { open: openUpdate } = useUpdateDetails();
  const { update_id, result, error } = outcome ?? {};
  const errors = [...(result?.errors ?? []), ...(error ? [error] : [])];
  return (
    <Stack gap="xs">
      <Group gap="xs">
        <ICONS.Server size="1rem" />
        <Text fw={600}>{server_name}</Text>
        {!outcome && <Loader size="1rem" />}
        {result && (
          <Text>
            {result.deleted} of {items.length}{" "}
            {result.unknown ? "known to be deleted" : "deleted"}
          </Text>
        )}
        {update_id && (
          <Anchor
            component="button"
            type="button"
            size="sm"
            c="inherit"
            td="underline"
            onClick={() => {
              close();
              openUpdate(update_id);
            }}
          >
            Show the log
          </Anchor>
        )}
      </Group>
      {errors.map((error) => (
        <Text key={error} c="red" role="alert">
          {error}
        </Text>
      ))}
      {outcome && isUnknown(outcome) && (
        <Text>
          It may still be running, or may have deleted items. Updates shows{" "}
          {result ? "what is known" : "whether it ran and how it went"}, and a
          new scan shows what is left.
        </Text>
      )}
      {!!result?.others.length && (
        <List spacing={4}>
          {result.others.map((line, i) => (
            <List.Item key={i}>
              <Text size="sm" style={{ overflowWrap: "anywhere" }}>
                {line}
              </Text>
            </List.Item>
          ))}
        </List>
      )}
      {result?.free && (
        <Text c="dimmed" size="sm">
          {result.free}
        </Text>
      )}
    </Stack>
  );
}
