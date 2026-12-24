import {
  BoxProps,
  Flex,
  FlexProps,
  Group,
  Stack,
  Text,
  UnstyledButton,
} from "@mantine/core";
import { Types } from "tegu_client";
import { AlertTriangle, Check } from "lucide-react";
import { fmtDate } from "mogh_ui";
import { ICONS } from "@/lib/icons";
import { useAlertDetails } from "./details";
import AlertLevel from "./level";
import AlertTarget from "./target";
import { fmtAlertKind } from "@/lib/formatting";
import { alertDisk } from "@/lib/alert-facts";
import { hexColorByIntention } from "mogh_ui";

export default function AlertCard({
  alert,
  smallHidden,
  accent,
  onClick: _onClick,
  large,
}: {
  alert: Types.Alert;
  smallHidden?: boolean;
  accent?: boolean;
  onClick?: () => void;
  large?: boolean;
}) {
  const { open: openDetails } = useAlertDetails();
  const disk = alertDisk(alert.data);

  const FirstRow = (flexProps: FlexProps) => (
    <Flex justify="space-between" fz={{ base: "sm", lg: "md" }} {...flexProps}>
      <Group wrap="nowrap" gap="xs">
        <Icon alert={alert} />
        {/* For the keyboard: its click is the card's. */}
        <UnstyledButton fz="inherit">
          {fmtAlertKind(alert.data.type)}
        </UnstyledButton>
      </Group>
      <Group c="dimmed" wrap="nowrap" gap="xs">
        <ICONS.Calendar size="1rem" />
        {fmtDate(new Date(alert.ts))}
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
    const alertId = alert._id?.$oid;
    if (alertId) openDetails(alertId);
    _onClick?.();
  };

  if (large) {
    return (
      <Stack onClick={onClick} gap="0.4rem" {...containerProps}>
        <FirstRow />
        <Flex justify="space-between" align="center" gap="xs" c="dimmed">
          <Group gap="xs">
            <AlertTarget alert={alert} onClick={_onClick} />
            {disk && <Text size="sm">{disk}</Text>}
          </Group>
          <AlertLevel level={alert.level} />
        </Flex>
      </Stack>
    );
  } else {
    return <FirstRow onClick={onClick} {...containerProps} />;
  }
}

const Icon = ({ alert }: { alert: Types.Alert }) => {
  if (alert.resolved) {
    return <Check size="1rem" color={hexColorByIntention("Good")} />;
  } else if (alert.level !== Types.SeverityLevel.Critical) {
    return <AlertTriangle size="1rem" color={hexColorByIntention("Warning")} />;
  } else {
    return (
      <AlertTriangle size="1rem" color={hexColorByIntention("Critical")} />
    );
  }
};
