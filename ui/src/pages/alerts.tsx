import { useAlertDetails } from "@/components/alerts/details";
import AlertLevel from "@/components/alerts/level";
import HistoryTarget from "@/components/history-target";
import AlertRules from "@/components/alert-rules";
import { alertName, DISK_ALERT } from "@/lib/alert-kinds";
import { alertLevelIntention } from "@/lib/color";
import { useRead, useSetTitle, useTabParam } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Group, Pagination, Stack, Text } from "@mantine/core";
import { keepPreviousData } from "@tanstack/react-query";
import { Types } from "komodo_client";
import {
  DataTable,
  fmtDateWithMinutes,
  fmtUpperCamelcase,
  LabelledSwitch,
  MobileFriendlyTabs,
  Page,
  StatusBadge,
} from "mogh_ui";
import { useState } from "react";

export default function Alerts() {
  useSetTitle("Alerts");
  const [tab, setTab] = useTabParam(["Alerts", "Rules"]);
  return (
    <Page
      title="Alerts"
      icon={ICONS.Alert}
      description="Disks filling up, on any server."
      mb="30vh"
    >
      <MobileFriendlyTabs
        value={tab}
        onValueChange={setTab}
        tabs={[
          { value: "Alerts", icon: ICONS.Alert, content: <AlertHistory /> },
          { value: "Rules", icon: ICONS.Settings, content: <AlertRules /> },
        ]}
      />
    </Page>
  );
}

function AlertHistory() {
  const [onlyOpen, setOnlyOpen] = useState(false);
  const [olderKinds, setOlderKinds] = useState(false);
  const [page, setPage] = useState(0);
  const { open: openDetails } = useAlertDetails();

  // Versions before 3.0 also had alerts about CPU, memory, containers
  // and more. A new installation has none, and doesn't hear of them.
  const hasOlderKinds = !!useRead("ListAlerts", {
    query: { "data.type": { $ne: DISK_ALERT } },
  }).data?.alerts.length;

  const { data, isPending } = useRead(
    "ListAlerts",
    {
      query: {
        "data.type": olderKinds ? undefined : DISK_ALERT,
        resolved: onlyOpen ? false : undefined,
      },
      page,
    },
    // Core opens and closes alerts by itself, without an Update.
    { placeholderData: keepPreviousData, refetchInterval: 15_000 },
  );

  return (
    <Stack>
      <Group>
        <LabelledSwitch
          label="Only open"
          checked={onlyOpen}
          onCheckedChange={(onlyOpen) => {
            setOnlyOpen(onlyOpen);
            setPage(0);
          }}
        />
        {hasOlderKinds && (
          <LabelledSwitch
            label="Show older kinds"
            checked={olderKinds}
            onCheckedChange={(olderKinds) => {
              setOlderKinds(olderKinds);
              setPage(0);
            }}
          />
        )}
      </Group>
      <DataTable
        tableKey="alerts-v2"
        loading={isPending}
        data={data?.alerts ?? []}
        onRowClick={(row) => row._id?.$oid && openDetails(row._id.$oid)}
        columns={[
          {
            // The older kinds are also about other things.
            header: olderKinds ? "Target" : "Server",
            cell: ({ row }) => (
              <HistoryTarget
                target={row.original.target}
                name={alertName(row.original.data)}
              />
            ),
          },
          olderKinds && {
            header: "Kind",
            cell: ({ row }) => fmtUpperCamelcase(row.original.data.type),
          },
          {
            header: "Disk",
            cell: ({ row }) =>
              row.original.data.type === DISK_ALERT &&
              row.original.data.data.path,
          },
          {
            header: "Usage",
            cell: ({ row }) =>
              row.original.data.type === DISK_ALERT && (
                <DiskUsage disk={row.original.data.data} />
              ),
          },
          {
            header: "Level",
            cell: ({ row }) => <AlertLevel level={row.original.level} />,
          },
          {
            header: "Status",
            cell: ({ row }) => (
              <StatusBadge
                text={row.original.resolved ? "RESOLVED" : "OPEN"}
                intent={
                  row.original.resolved
                    ? "Good"
                    : alertLevelIntention(row.original.level)
                }
              />
            ),
          },
          {
            header: "Since",
            accessorFn: ({ ts }) => fmtDateWithMinutes(new Date(ts)),
          },
        ]}
      />
      {(page > 0 || !!data?.next_page) && (
        <Pagination
          total={data?.next_page ? page + 2 : page + 1}
          value={page + 1}
          onChange={(page) => setPage(page - 1)}
        />
      )}
    </Stack>
  );
}

function DiskUsage({
  disk: { used_gb, total_gb },
}: {
  disk: Pick<Types.SingleDiskUsage, "used_gb" | "total_gb">;
}) {
  return (
    <Group gap="xs" wrap="nowrap">
      <Text fw={600}>
        {total_gb ? ((used_gb / total_gb) * 100).toFixed(0) : 0}%
      </Text>
      <Text c="dimmed" size="sm">
        {used_gb.toFixed(0)} of {total_gb.toFixed(0)} GB
      </Text>
    </Group>
  );
}
