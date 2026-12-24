import HistoryTarget from "@/components/history-target";
import { alertName } from "@/lib/alert-kinds";
import { SystemTarget } from "@/resources/link";
import { Types } from "komodo_client";

/** What an alert is about: mostly a server, or one of the daily jobs. */
export default function AlertTarget({
  alert: { target, data },
  onClick,
}: {
  alert: Types.Alert;
  /** Called by the link of a server, eg. to close the dialog it is in. */
  onClick?: () => void;
}) {
  const name = alertName(data);
  return data.type === "JobFailed" ? (
    <SystemTarget label={name} />
  ) : (
    <HistoryTarget target={target} name={name} onClick={onClick} />
  );
}
