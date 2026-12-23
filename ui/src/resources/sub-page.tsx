import { useServer } from "./server";
import {
  EntityHeader,
  EntityHeaderProps,
  EntityPage,
  EntityPageProps,
  PageBreadcrumbs,
} from "mogh_ui";
import { ReactNode } from "react";
import { Group, Stack, Text } from "@mantine/core";
import { DividedChildren } from "mogh_ui";
import ResourceLink from "./link";
import ResourceDescription from "./description";
import { resourceTypeCrumb } from "@/lib/utils";
import ResourceUpdates from "@/components/updates/resource";

export interface ResourceSubPageProps extends EntityHeaderProps {
  /** The server the page belongs to. */
  serverId: string;
  pageProps?: EntityPageProps;
  entityTypeName?: string;
  info?: ReactNode;
  children?: ReactNode;
}

export default function ResourceSubPage({
  serverId,
  pageProps,
  entityTypeName,
  info,
  children,
  ...headerProps
}: ResourceSubPageProps) {
  const server = useServer(serverId);
  const Header = (
    <Stack justify="space-between">
      <Stack gap="md" pb="md" className="bordered-light" bdrs="md">
        <EntityHeader {...headerProps} />
        <DividedChildren px="md">
          {entityTypeName && <Text>{entityTypeName}</Text>}
          <ResourceLink type="Server" id={serverId} />
          {info}
        </DividedChildren>
      </Stack>
      <ResourceDescription id={serverId} />
    </Stack>
  );
  return (
    <EntityPage
      {...pageProps}
      backTo={pageProps?.backTo ?? `/servers/${serverId}`}
      breadcrumbs={
        pageProps?.breadcrumbs ?? (
          <PageBreadcrumbs
            items={[
              resourceTypeCrumb("Server"),
              {
                label: server?.name ?? "Unknown",
                to: `/servers/${serverId}`,
              },
              { label: headerProps.name },
            ]}
          />
        )
      }
    >
      <Stack hiddenFrom="lg" w="100%">
        {Header}
        <ResourceUpdates type="Server" id={serverId} />
      </Stack>
      <Group
        visibleFrom="lg"
        gap="xl"
        w="100%"
        align="stretch"
        grow
        preventGrowOverflow={false}
      >
        {Header}
        <ResourceUpdates type="Server" id={serverId} />
      </Group>

      <Stack gap="xl">{children}</Stack>
    </EntityPage>
  );
}
