import { useRead } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Group, Pagination, Text } from "@mantine/core";
import { keepPreviousData } from "@tanstack/react-query";
import { Types } from "komodo_client";
import { DataTable, fmtDateWithMinutes, Section } from "mogh_ui";
import { useState } from "react";

/** The logins of the account recorded by Core, most recent first. */
export default function LoginRecordsTable({
  userId,
}: {
  userId: string | undefined;
}) {
  const [page, setPage] = useState(0);
  const { data, isPending } = useRead(
    "ListLoginRecords",
    { user: userId, page },
    // Keep the previous rows visible while fetching the next page.
    { placeholderData: keepPreviousData },
  );

  return (
    <Section
      title="Recent logins"
      titleFz="h3"
      icon={<ICONS.Login size="1.3rem" />}
      isPending={isPending}
      actions={
        (page > 0 || !!data?.next_page) && (
          <Pagination.Root
            total={data?.next_page ? page + 2 : page + 1}
            value={page + 1}
            onChange={(page) => setPage(page - 1)}
          >
            <Group gap="0.2rem" justify="center">
              <Pagination.First />
              <Pagination.Previous />
              <Pagination.Items />
              <Pagination.Next />
            </Group>
          </Pagination.Root>
        )
      }
      withBorder
    >
      <DataTable
        tableKey="login-records-v1"
        data={data?.records ?? []}
        noResults={<Text c="dimmed">No logins recorded.</Text>}
        columns={[
          {
            header: "Time",
            accessorKey: "ts",
            cell: ({ row }) => fmtDateWithMinutes(new Date(row.original.ts)),
          },
          {
            header: "Method",
            accessorFn: (record) => loginKindLabel(record.kind),
          },
          {
            header: "2FA",
            accessorKey: "second_factor",
            cell: ({ row }) =>
              row.original.second_factor ? (
                secondFactorLabel(row.original.second_factor)
              ) : (
                <Text c="dimmed" size="sm">
                  None
                </Text>
              ),
          },
          {
            header: "IP",
            accessorKey: "ip",
            cell: ({ row }) => <Text ff="monospace">{row.original.ip}</Text>,
          },
        ]}
      />
    </Section>
  );
}

/**
 * How the login was made. Before v3 there were others than the one with
 * a password.
 */
function loginKindLabel(kind: Types.LoginRecordKind) {
  switch (kind.type) {
    case "Local":
      return "Local";
    case "Provider":
      return kind.data.provider_name;
    case "Workload":
      return `${kind.data.issuer_name} / ${kind.data.rule_name}`;
  }
}

function secondFactorLabel(factor: Types.LoginSecondFactor) {
  switch (factor) {
    case Types.LoginSecondFactor.Passkey:
      return "Passkey";
    case Types.LoginSecondFactor.Totp:
      return "TOTP";
    case Types.LoginSecondFactor.TotpRecovery:
      return "Recovery code";
  }
}
