import { useListItem } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { RequiredResourceComponents } from "..";
import { Types } from "komodo_client";
import { hexColorByIntention } from "mogh_ui";

/** Alert destinations. They are edited under Alerts, and have no page. */
export function useAlerter(
  id: string | undefined,
  useName?: boolean,
  refetchInterval?: number | false,
) {
  return useListItem("Alerter", id, useName, refetchInterval);
}

export const AlerterComponents: RequiredResourceComponents<Types.AlerterListItemInfo> =
  {
    useListItem: useAlerter,

    Icon: ({ id, size = "1rem", noColor }) => {
      const enabled = useAlerter(id)?.info.enabled;
      const color =
        enabled === undefined || noColor
          ? undefined
          : hexColorByIntention(enabled ? "Good" : "Critical");
      return <ICONS.Alerter size={size} color={color} />;
    },
  };
