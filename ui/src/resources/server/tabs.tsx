import { serverVersionMismatch } from "@/lib/server-version";
import TabsView, { ViewTab } from "@/components/tabs-view";
import { useRead } from "@/lib/hooks";
import { useServer } from ".";
import { Types } from "komodo_client";
import { serverStateIntention } from "@/lib/color";
import ServerConfig from "./config";
import { ICONS } from "@/lib/icons";
import ServerDockerResources from "./docker";
import ServerStats from "./stats";

type ServerTabsView = "Stats" | "Docker" | "Config";

export default function ServerTabs({ id }: { id: string }) {
  const coreVersion = useRead("GetVersion", {}).data?.version;
  const serverInfo = useServer(id)?.info;
  const notReachable = serverInfo?.state !== Types.ServerState.Ok;

  const tabs: ViewTab<ServerTabsView>[] = [
    {
      value: "Stats",
      icon: ICONS.Stats,
      render: (selector) => <ServerStats id={id} titleOther={selector} />,
    },
    {
      value: "Docker",
      icon: ICONS.Docker,
      disabled: notReachable,
      render: (selector) => (
        <ServerDockerResources id={id} titleOther={selector} />
      ),
    },
    {
      value: "Config",
      icon: ICONS.Settings,
      render: (selector) => <ServerConfig id={id} titleOther={selector} />,
    },
  ];

  return (
    <TabsView
      // Its own key: "server" remembers Config for whoever used 2.4.
      kind="server-page"
      tabs={tabs}
      fallback="Stats"
      color={serverStateIntention(
        serverInfo?.state,
        serverVersionMismatch(coreVersion, serverInfo?.version),
      )}
    />
  );
}
