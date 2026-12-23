import { ColorIntention } from "mogh_ui";
import TabsView, { ViewTab } from "@/components/tabs-view";
import { Types } from "komodo_client";
import { ICONS } from "@/lib/icons";
import LogSection from "@/components/log-section";
import InspectSection from "@/components/inspect-section";

export type ContainerTabsView = "Log" | "Inspect";

export interface ContainerTabsProps {
  server: string;
  container: string;
  state: Types.ContainerStateStatusEnum;
  intent: ColorIntention;
  inspect: Types.Container | undefined;
  inspectPending: boolean;
  inspectError: boolean;
}

export default function ContainerTabs({
  server,
  container,
  state,
  intent,
  inspect,
  inspectPending,
  inspectError,
}: ContainerTabsProps) {
  const disabled = state === Types.ContainerStateStatusEnum.Empty;

  const tabs: ViewTab<ContainerTabsView>[] = [
    {
      value: "Log",
      disabled,
      icon: ICONS.Log,
      render: (selector) => (
        <LogSection
          target={{ serverId: server, container }}
          titleOther={selector}
          disabled={disabled}
        />
      ),
    },
    {
      value: "Inspect",
      disabled,
      icon: ICONS.Inspect,
      render: (selector) => (
        <InspectSection
          json={inspect}
          isPending={inspectPending}
          isError={inspectError}
          titleOther={selector}
        />
      ),
    },
  ];

  return (
    <TabsView kind="container" tabs={tabs} fallback="Log" color={intent} />
  );
}
