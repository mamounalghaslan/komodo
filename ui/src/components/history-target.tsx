import { useListItemQuery, useRead } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { fmtResourceType } from "@/lib/formatting";
import ResourceLink, { SystemTarget } from "@/resources/link";
import { Group, Text } from "@mantine/core";
import { Types } from "komodo_client";
import { ReactNode } from "react";

/**
 * What an Update or an alert is about. Only a server which still exists
 * has a page to link to. The other types are the alert destinations and
 * what older versions of Komodo managed: history keeps their names.
 */
export default function HistoryTarget({
  target,
  name,
  template,
  onClick,
  noColor,
}: {
  target: Types.ResourceTarget;
  /** The name the history has. Without it, the current one is looked up. */
  name?: string;
  /** Whether it is a server template of an older version. */
  template?: boolean;
  /** Called by the link of a server, eg. to close the dialog it is in. */
  onClick?: () => void;
  noColor?: boolean;
}) {
  switch (target.type) {
    case "System":
      return <SystemTarget />;
    case "Server":
      return (
        <ServerTarget
          id={target.id}
          name={name}
          template={template}
          onClick={onClick}
          noColor={noColor}
        />
      );
    case "Alerter":
      return <DestinationTarget id={target.id} name={name} />;
    default: {
      // The generated types only have what this version still knows.
      const { type } = target as { type: string };
      return <PlainTarget type={fmtResourceType(type)} name={name} />;
    }
  }
}

/** A target without a page: its name (if known) and what it is. */
function PlainTarget({
  icon,
  type,
  name,
}: {
  icon?: ReactNode;
  type: string;
  name?: string;
}) {
  return (
    <Group gap="xs" wrap="nowrap">
      {icon}
      {name && <Text style={{ textWrap: "nowrap" }}>{name}</Text>}
      <Text c="dimmed" size="sm" style={{ textWrap: "nowrap" }}>
        {type}
      </Text>
    </Group>
  );
}

function ServerTarget({
  id,
  name,
  template,
  onClick,
  noColor,
}: {
  id: string;
  name?: string;
  template?: boolean;
  onClick?: () => void;
  noColor?: boolean;
}) {
  const { data } = useListItemQuery("Server", id);
  if (data && !data.length) {
    return (
      <PlainTarget
        icon={<ICONS.Server size="1rem" />}
        type={template ? "Server template" : "Deleted server"}
        name={name}
      />
    );
  }
  return (
    <ResourceLink type="Server" id={id} onClick={onClick} noColor={noColor} />
  );
}

function DestinationTarget({ id, name }: { id: string; name?: string }) {
  const { data } = useRead("ListFullAlerters", { limit: 0 });
  const current = data?.find((alerter) => alerter._id?.$oid === id)?.name;
  return (
    <PlainTarget
      icon={<ICONS.Alerter size="1rem" />}
      type={
        data && !current ? "Deleted alert destination" : "Alert destination"
      }
      name={current ?? name}
    />
  );
}
