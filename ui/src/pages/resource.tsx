import ResourceUpdates from "@/components/updates/resource";
import {
  useListItemQuery,
  usePushRecentlyViewed,
  useResourceParamType,
  useSetTitle,
} from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import {
  SERVER_INFO,
  ServerPageHeader,
  useFullServer,
  useServer,
} from "@/resources/server";
import ServerTabs from "@/resources/server/tabs";
import { DividedChildren, EntityPage } from "mogh_ui";
import { PageBreadcrumbs } from "mogh_ui";
import { Group, Stack, Text } from "@mantine/core";
import { Link, Navigate, useParams } from "react-router-dom";
import { resourceTypeCrumb } from "@/lib/utils";
import ResourceDescription from "@/resources/description";
import ResourceNotFound from "@/resources/not-found";

export default function Resource() {
  const type = useResourceParamType();
  const id = useParams().id as string;

  // Only servers have a page. A first segment naming no such type (eg.
  // /settings/login-providers, a typo, a page of a removed feature):
  // the list page shows Not Found for it too.
  if (type !== "Server") return <ResourceNotFound type={undefined} />;
  if (!id) return null;

  // Keyed by the server: the route keeps the page mounted when it
  // moves to another server whose list item is cached. What the
  // components of the page keep (an open dialog, the text of a field)
  // belongs to the server before, and would be saved on this one.
  return <ServerPage key={id} id={id} />;
}

function ServerPage({ id }: { id: string }) {
  // Same query as `useListItem` under the hood, so they share the cache entry.
  // Used to distinguish "still loading" from "server doesn't exist".
  const servers = useListItemQuery("Server", id).data;
  const server = useServer(id);

  usePushRecentlyViewed({ type: "Server", id });
  useSetTitle(server?.name);

  if (!server) {
    // A url naming the server (a link built from a name, or typed):
    // the lookup above also matches names, show it under its id.
    const named = servers?.find((item) => item.name === id);
    if (named) {
      return <Navigate to={`/servers/${named.id}`} replace />;
    }
    if (servers) return <ResourceNotFound type="Server" />;
    else return null;
  }

  return (
    <EntityPage
      backTo="/"
      breadcrumbs={
        <PageBreadcrumbs
          items={[resourceTypeCrumb("Server"), { label: server.name }]}
        />
      }
    >
      <Stack hiddenFrom="lg" w="100%">
        <ServerHeader id={id} />
        <ResourceUpdates type="Server" id={id} />
      </Stack>
      <Group
        visibleFrom="lg"
        gap="xl"
        w="100%"
        align="stretch"
        grow
        preventGrowOverflow={false}
      >
        <ServerHeader id={id} />
        <ResourceUpdates type="Server" id={id} />
      </Group>

      <ServerTabs id={id} />
    </EntityPage>
  );
}

function ServerHeader({ id }: { id: string }) {
  const links = useFullServer(id)?.config?.links;

  return (
    <Stack justify="space-between">
      <Stack gap="md" pb="md" className="bordered-light" bdrs="md">
        <ServerPageHeader id={id} />
        <DividedChildren px="md">
          {Object.entries(SERVER_INFO).map(([key, Info]) => (
            <Info key={key} id={id} />
          ))}
        </DividedChildren>
        {links && links.length > 0 && (
          <Group px="md">
            {links.map((link) => (
              <Group
                key={link}
                renderRoot={(props) => (
                  <Link target="_blank" to={link} {...props} />
                )}
                gap="xs"
              >
                <ICONS.Link size="1rem" />
                <Text
                  className="hover-underline"
                  hiddenFrom="lg"
                  maw={150}
                  truncate
                >
                  {link}
                </Text>
                <Text
                  className="hover-underline"
                  visibleFrom="lg"
                  maw={250}
                  truncate
                >
                  {link}
                </Text>
              </Group>
            ))}
          </Group>
        )}
      </Stack>
      <ResourceDescription type="Server" id={id} />
    </Stack>
  );
}
