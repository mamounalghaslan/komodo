import { useServer } from "./server";
import {
  EntityHeader,
  EntityHeaderProps,
  EntityPage,
  EntityPageProps,
  PageBreadcrumbs,
} from "mogh_ui";
import { ReactNode } from "react";
import { Box, Stack, Text } from "@mantine/core";
import { DividedChildren } from "mogh_ui";
import ResourceLink from "./link";
import { resourceTypeCrumb } from "@/lib/utils";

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
      <Stack gap="md" pb="md" className="bordered-light" bdrs="md">
        <Box className="long-names">
          <EntityHeader {...headerProps} />
        </Box>
        <DividedChildren px="md">
          {entityTypeName && <Text>{entityTypeName}</Text>}
          <ResourceLink type="Server" id={serverId} />
          {info}
        </DividedChildren>
      </Stack>

      <Stack gap="xl">{children}</Stack>
    </EntityPage>
  );
}
