import {
  BoxProps,
  Flex,
  FlexProps,
  Group,
  Loader,
  Stack,
  Text,
  UnstyledButton,
} from "@mantine/core";
import { Types } from "komodo_client";
import { UpdateStatus } from "komodo_client/dist/types";
import { Check, Minus, X } from "lucide-react";
import { fmtOperation, fmtVersion } from "@/lib/formatting";
import { versionIsNone } from "@/lib/utils";
import { ICONS } from "@/lib/icons";
import UserName from "@/components/user-name";
import { useUpdateDetails } from "./details";
import HistoryTarget from "@/components/history-target";
import { fmtDate, hexColorByIntention } from "mogh_ui";

export default function UpdateCard({
  update,
  smallHidden,
  accent,
  onClick: _onClick,
  large,
}: {
  update: Types.UpdateListItem;
  smallHidden?: boolean;
  accent?: boolean;
  onClick?: () => void;
  large?: boolean;
}) {
  const { open: openDetails } = useUpdateDetails();

  const FirstRow = (flexProps: FlexProps) => (
    <Flex
      justify="space-between"
      fz={{ base: "xs", md: "sm", lg: "md" }}
      {...flexProps}
    >
      <Group wrap="nowrap" gap="xs">
        <Icon update={update} />
        {/* For the keyboard: its click is the card's. */}
        <UnstyledButton fz="inherit">
          {fmtOperation(update.operation)}
        </UnstyledButton>
        {update.no_op && <Text c="dimmed">no changes</Text>}
        {!versionIsNone(update.version) && (
          <Group c="dimmed" gap="xs">
            <ICONS.Version size="1rem" />
            {fmtVersion(update.version)}
          </Group>
        )}
      </Group>
      <Group c="dimmed" wrap="nowrap" gap="xs">
        <ICONS.Calendar size="1rem" />
        {fmtDate(new Date(update.start_ts))}
      </Group>
    </Flex>
  );

  const containerProps: BoxProps = {
    visibleFrom: smallHidden ? "xl" : undefined,
    style: {
      cursor: "pointer",
      borderBottom: "1px solid var(--mantine-color-accent-border-4)",
    },
    px: "lg",
    py: "sm",
    bg: accent ? "accent.0" : undefined,
  };

  const onClick = () => {
    openDetails(update.id);
    _onClick?.();
  };

  if (large) {
    return (
      <Stack onClick={onClick} gap="0" {...containerProps}>
        <FirstRow />
        <Flex justify="space-between" c="dimmed" fz={{ base: "sm", lg: "md" }}>
          <Group gap="xs">
            <HistoryTarget
              target={update.target}
              name={update.target_name}
              template={update.target_template}
              onClick={_onClick}
              noColor
            />
          </Group>
          <UserName userId={update.operator} />
        </Flex>
      </Stack>
    );
  } else {
    return <FirstRow onClick={onClick} {...containerProps} />;
  }
}

const Icon = ({ update }: { update: Types.UpdateListItem }) => {
  if (update.status === UpdateStatus.Complete) {
    // The run found nothing to do.
    if (update.no_op)
      return <Minus size="1rem" color="var(--mantine-color-dimmed)" />;
    if (update.success)
      return <Check size="1rem" color={hexColorByIntention("Good")} />;
    else return <X size="1rem" color={hexColorByIntention("Critical")} />;
  } else return <Loader size="1rem" />;
};
