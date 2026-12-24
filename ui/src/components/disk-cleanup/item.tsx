import { imageText } from "@/lib/disk";
import { ICONS } from "@/lib/icons";
import { Badge } from "@mantine/core";
import { Types } from "komodo_client";

const KIND_ICONS = {
  [Types.DiskItemKind.Container]: ICONS.Container,
  [Types.DiskItemKind.Image]: ICONS.Image,
  [Types.DiskItemKind.Volume]: ICONS.Volume,
  [Types.DiskItemKind.BuildCache]: ICONS.Build,
  [Types.DiskItemKind.CiCache]: ICONS.Build,
} satisfies { [kind in Types.DiskItemKind]: unknown };

export function KindIcon({ kind }: { kind: Types.DiskItemKind }) {
  const Icon = KIND_ICONS[kind];
  return (
    <Icon
      size="1rem"
      color="var(--mantine-color-dimmed)"
      style={{ flexShrink: 0 }}
    />
  );
}

/** What deleting the item loses, as far as Docker tells. */
export function Risk({ item }: { item: Types.DiskItem }) {
  const [color, text] = risk(item);
  return (
    <Badge
      color={color}
      variant="light"
      tt="none"
      fw={500}
      h="auto"
      mih="var(--badge-height)"
      styles={{ label: { whiteSpace: "normal", overflowWrap: "anywhere" } }}
    >
      {text}
    </Badge>
  );
}

function risk(item: Types.DiskItem): [color: string, text: string] {
  switch (item.kind) {
    case Types.DiskItemKind.Container:
      return ["yellow", "Loses its logs and files"];
    case Types.DiskItemKind.Image:
      return [
        item.origin === Types.ImageOrigin.Pulled ? "green" : "yellow",
        imageText(item),
      ];
    case Types.DiskItemKind.Volume:
      return ["red", "May hold data"];
    case Types.DiskItemKind.BuildCache:
    case Types.DiskItemKind.CiCache:
      return ["green", "Safe, gets rebuilt"];
  }
}
