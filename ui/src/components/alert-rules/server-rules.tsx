import {
  DiskRuleModeControl,
  draftLimits,
  LimitsDraft,
  Percent,
  ruleOfMode,
} from "@/components/disk-rule";
import {
  requestErrorMessage,
  useCanManage,
  useRead,
  useWrite,
} from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import ResourceLink from "@/resources/link";
import { Button, Group, Table, Text } from "@mantine/core";
import { Types } from "komodo_client";
import { hexColorByIntention, Section } from "mogh_ui";
import { useState } from "react";

/** The rule of each server, next to its fullest disk. */
export default function ServerRules() {
  const global = useRead("GetMonitorSettings", {}).data?.disk;
  const servers = useRead(
    "ListServers",
    { limit: 0 },
    { refetchInterval: 15_000 },
  ).data;
  return (
    <Section
      withBorder
      title="Per server"
      titleFz="h3"
      icon={<ICONS.Server size="1.2rem" />}
    >
      <Table.ScrollContainer minWidth={800}>
        <Table borderColor="accent-border">
          <Table.Thead>
            <Table.Tr>
              <Table.Th>Server</Table.Th>
              <Table.Th>Rule</Table.Th>
              <Table.Th>Warn above</Table.Th>
              <Table.Th>Critical above</Table.Th>
              <Table.Th>Fullest disk now</Table.Th>
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {global &&
              servers?.map((server) => (
                <ServerRule key={server.id} server={server} global={global} />
              ))}
          </Table.Tbody>
        </Table>
      </Table.ScrollContainer>
    </Section>
  );
}

function ServerRule({
  server,
  global,
}: {
  server: Types.ServerListItem;
  global: Types.DiskLimits;
}) {
  const canManage = useCanManage();
  // The rule on its way to Core shows at once.
  const [sent, setSent] = useState<Types.DiskAlertRule>();
  // Own limits while they are typed.
  const [draft, setDraft] = useState<LimitsDraft>();
  const [error, setError] = useState<string>();
  const { mutate, isPending } = useWrite("UpdateServer", {
    inlineError: true,
    onSuccess: () => setDraft(undefined),
    onError: (e) => setError(requestErrorMessage(e)),
    // After the list of servers is loaded again.
    onSettled: () => setSent(undefined),
  });
  const save = (disk_alerts: Types.DiskAlertRule) => {
    if (isPending) return;
    setError(undefined);
    setSent(disk_alerts);
    mutate({ id: server.id, config: { disk_alerts } });
  };

  const rule = sent ?? server.info.disk_alerts;
  const limits = rule.type === "Custom" ? rule.params : global;
  const own = draft ?? limits;
  const editOwn = (change: Partial<LimitsDraft>) => {
    setError(undefined);
    setDraft({ ...own, ...change });
  };
  const saveOwn = () => {
    if (draft) save({ type: "Custom", params: draftLimits(draft) });
  };

  return (
    <>
      <Table.Tr style={error ? { borderBottom: "none" } : undefined}>
        <Table.Td>
          <ResourceLink type="Server" id={server.id} />
        </Table.Td>
        <Table.Td>
          <DiskRuleModeControl
            value={rule.type}
            onChange={(mode) => {
              setDraft(undefined);
              save(ruleOfMode(mode, limits));
            }}
            disabled={!canManage}
          />
        </Table.Td>
        {rule.type === "Off" ? (
          <Table.Td colSpan={2}>
            <Text c="dimmed">No alerts</Text>
          </Table.Td>
        ) : rule.type === "Custom" ? (
          <>
            <Table.Td>
              <Percent
                ariaLabel={`Warn above, ${server.name}`}
                value={own.warning}
                onChange={(warning) => editOwn({ warning })}
                onEnter={saveOwn}
                disabled={!canManage}
              />
            </Table.Td>
            <Table.Td>
              <Group wrap="nowrap" gap="xs">
                <Percent
                  ariaLabel={`Critical above, ${server.name}`}
                  value={own.critical}
                  onChange={(critical) => editOwn({ critical })}
                  onEnter={saveOwn}
                  disabled={!canManage}
                />
                {draft && (
                  <Button size="xs" onClick={saveOwn} loading={isPending}>
                    Save
                  </Button>
                )}
              </Group>
            </Table.Td>
          </>
        ) : (
          <>
            <Table.Td>
              <Text c="dimmed">{global.warning} %</Text>
            </Table.Td>
            <Table.Td>
              <Text c="dimmed">{global.critical} %</Text>
            </Table.Td>
          </>
        )}
        <Table.Td>
          <FullestDisk
            disks={server.info.stats?.disks ?? []}
            limits={rule.type === "Off" ? undefined : limits}
          />
        </Table.Td>
      </Table.Tr>
      {error && (
        <Table.Tr>
          <Table.Td colSpan={5} pt={0}>
            <Text c="red" size="sm" role="alert">
              {server.name}: {error}
            </Text>
          </Table.Td>
        </Table.Tr>
      )}
    </>
  );
}

function FullestDisk({
  disks,
  limits,
}: {
  disks: Types.SingleDiskUsage[];
  /** Undefined without alerts. */
  limits: Types.DiskLimits | undefined;
}) {
  const percent = ({ used_gb, total_gb }: Types.SingleDiskUsage) =>
    total_gb ? (used_gb / total_gb) * 100 : 0;
  const disk = [...disks].sort((a, b) => percent(b) - percent(a))[0];
  if (!disk) return null;
  const usage = percent(disk);
  const intent =
    !limits || usage < limits.warning
      ? undefined
      : usage < limits.critical
        ? "Warning"
        : "Critical";
  return (
    <Group gap="xs" wrap="nowrap">
      <Text
        fw={intent ? 600 : undefined}
        c={intent && hexColorByIntention(intent)}
      >
        {usage.toFixed(0)}%
      </Text>
      <Text c="dimmed" size="sm">
        {disk.mount}
      </Text>
    </Group>
  );
}
