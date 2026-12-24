import {
  readQueryOptions,
  sendRead,
  useCanWrite,
  useIsAuthenticated,
  useRead,
  useWrite,
} from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { rotatedServers } from "@/lib/key-rotation";
import { useRunAndReport } from "@/lib/run-and-report";
import ResourceLink from "@/resources/link";
import { Group, Stack, Switch, Table, Text } from "@mantine/core";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Types } from "komodo_client";
import { ConfirmModal, CopyText, fmtDateWithMinutes } from "mogh_ui";
import AddServer from "./add-server";

/** The servers, their agents and the keys they log in with. */
export default function ServerSettings() {
  const { data } = useRead(
    "ListServers",
    { limit: 0 },
    { refetchInterval: 15_000 },
  );
  const servers = data ?? [];
  const rotations = useLastRotations(servers);
  return (
    <Stack gap="xl">
      <Group justify="space-between">
        <Text c="dimmed">
          Adding a server gives you a key and the settings for its agent.
        </Text>
        <AddServer taken={servers.map(({ name }) => name)} />
      </Group>
      <Table.ScrollContainer
        minWidth={900}
        className="bordered-light"
        bdrs="md"
        px="lg"
        pb="sm"
      >
        <Table borderColor="accent-border">
          <Table.Thead>
            <Table.Tr>
              <Table.Th>Server</Table.Th>
              <Table.Th>Address</Table.Th>
              <Table.Th>Agent version</Table.Th>
              <Table.Th>Key</Table.Th>
              <Table.Th>Key last rotated</Table.Th>
              <Table.Th>Monitored</Table.Th>
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {data?.length === 0 && (
              <Table.Tr>
                <Table.Td colSpan={6}>
                  <Text c="dimmed">
                    No servers yet. Add the first one with the button above.
                  </Text>
                </Table.Td>
              </Table.Tr>
            )}
            {servers.map((server) => (
              <ServerRow
                key={server.id}
                server={server}
                rotated={rotations && (rotations[server.id] ?? null)}
              />
            ))}
          </Table.Tbody>
        </Table>
      </Table.ScrollContainer>
      <CoreKey servers={servers} />
    </Stack>
  );
}

function ServerRow({
  server,
  rotated,
}: {
  server: Types.ServerListItem;
  /** Undefined while loading, `null` without a record of one. */
  rotated: number | null | undefined;
}) {
  const canWrite = useCanWrite();
  const { mutate, isPending } = useWrite("UpdateServer");
  return (
    <Table.Tr>
      <Table.Td>
        <ResourceLink type="Server" id={server.id} />
      </Table.Td>
      <Table.Td>
        {server.info.address || <Text c="dimmed">Connects to Komodo</Text>}
      </Table.Td>
      <Table.Td>{server.info.version}</Table.Td>
      <Table.Td>
        <Text
          ff="monospace"
          size="sm"
          truncate
          maw={180}
          title={server.info.public_key}
        >
          {server.info.public_key}
        </Text>
      </Table.Td>
      <Table.Td>
        {rotated ? (
          fmtDateWithMinutes(new Date(rotated))
        ) : rotated === null ? (
          <Text c="dimmed">No record</Text>
        ) : null}
      </Table.Td>
      <Table.Td>
        <Switch
          checked={server.info.state !== Types.ServerState.Disabled}
          onChange={(e) =>
            mutate({
              id: server.id,
              config: { enabled: e.currentTarget.checked },
            })
          }
          disabled={!canWrite || isPending}
          aria-label={`Monitor ${server.name}`}
        />
      </Table.Td>
    </Table.Tr>
  );
}

/** How many Updates to look through for the last rotations. */
const ROTATIONS_SEARCHED = 30;

/**
 * When the key of each server was last rotated, by server id. Only the
 * logs of the Updates tell: they are read newest first, until every
 * server is found.
 */
function useLastRotations(
  servers: Types.ServerListItem[],
): Record<string, number> | undefined {
  const qc = useQueryClient();
  const authenticated = useIsAuthenticated();
  const names = servers.map(({ id, name }) => ({ id, name }));
  return useQuery({
    // Under "ListUpdates": a finished rotation reads it again.
    queryKey: ["ListUpdates", "LastRotations", names],
    enabled: authenticated && names.length > 0,
    queryFn: async () => {
      const { updates } = await sendRead("ListUpdates", {
        query: {
          operation: {
            $in: [
              Types.Operation.RotateAllServerKeys,
              Types.Operation.UpdateServerKey,
            ],
          },
          status: Types.UpdateStatus.Complete,
        },
      });
      const found: Record<string, number> = {};
      for (const { id, start_ts } of updates.slice(0, ROTATIONS_SEARCHED)) {
        if (names.every((server) => server.id in found)) break;
        const update = await qc.fetchQuery({
          ...readQueryOptions("GetUpdate", { id }, true),
          // It is complete, so it stays as it is.
          staleTime: Infinity,
        });
        for (const server of rotatedServers(update, names)) {
          found[server] ??= start_ts;
        }
      }
      return found;
    },
  }).data;
}

/** The key the agents know Komodo by. */
function CoreKey({ servers }: { servers: Types.ServerListItem[] }) {
  const key = useRead("GetCoreInfo", {}).data?.public_key;
  if (!key) return null;
  return (
    <Group gap="xs">
      <Text c="dimmed">Komodo's own public key</Text>
      <CopyText content={key} label="public key" ff="monospace" />
      <RotateCoreKey servers={servers} />
    </Group>
  );
}

function RotateCoreKey({ servers }: { servers: Types.ServerListItem[] }) {
  const canWrite = useCanWrite();
  const { run, running } = useRunAndReport("RotateCoreKeys");
  // Core refuses to go on without them, unless told to.
  const offline = servers.filter(
    ({ info }) => info.state === Types.ServerState.NotOk,
  );
  return (
    <ConfirmModal
      icon={<ICONS.RotateKey size="1rem" />}
      title="Rotate Komodo's own key"
      // Closes once Core accepted it, and stays open when it refused.
      onConfirm={() => run({ force: offline.length > 0 })}
      disabled={!canWrite || running}
      targetProps={{ size: "xs" }}
      confirmButtonContent="Rotate"
      topAdditonal={
        <Stack gap="xs">
          <Text>
            Komodo makes itself a new key and hands it to every server that is
            online.
          </Text>
          {offline.length > 0 && (
            <Text c="red">
              Offline now: {offline.map(({ name }) => name).join(", ")}. Rotate
              anyway, and you have to give the new key to{" "}
              {offline.length === 1 ? "its agent" : "their agents"} by hand.
            </Text>
          )}
        </Stack>
      }
    >
      Rotate
    </ConfirmModal>
  );
}
