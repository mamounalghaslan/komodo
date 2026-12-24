import { fmtDateWithMinutes, fmtDuration } from "mogh_ui";
import { useInvalidate, useRead, useWrite } from "@/lib/hooks";
import { ActionIcon, Button, Drawer, Group, Stack, Text } from "@mantine/core";
import ErrorBoundary from "@/components/error-boundary";
import { ICONS } from "@/lib/icons";
import { Clock, Link2 } from "lucide-react";
import { CopyButton } from "mogh_ui";
import { LoadingScreen } from "mogh_ui";
import { atom, useAtom } from "jotai";
import AlertTarget from "./target";
import { fmtAlertKind } from "@/lib/formatting";
import { alertFacts } from "@/lib/alert-facts";
import { notifications } from "@mantine/notifications";
import { ConfirmButton } from "mogh_ui";
import { Link, To, useLocation, useNavigate } from "react-router-dom";

const alertDetailsAtom = atom<string>();

/** There is one alert details modal mounted, just change the target alert id */
export function useAlertDetails() {
  const [alertId, setAlertId] = useAtom(alertDetailsAtom);
  return {
    alertId,
    open: (alertId: string) => setAlertId(alertId),
    close: () => setAlertId(undefined),
  };
}

export default function AlertDetails({
  alertId: __alertId,
}: {
  alertId?: string;
}) {
  const { alertId: _alertId, close } = useAlertDetails();
  const alertId = __alertId ?? _alertId;
  // https://github.com/remix-run/react-router/discussions/9788#discussioncomment-4604278
  const navTo = (useLocation().key === "default" ? "/" : -1) as To;
  const nav = useNavigate();
  const onClose = __alertId ? () => nav(navTo) : close;
  return (
    <Drawer
      opened={!!alertId}
      onClose={onClose}
      styles={{
        content: {
          flex: "none",
          width: 1400,
          maxWidth: "calc(100vw - 2rem)",
          height: "fit-content",
        },
      }}
      withCloseButton={false}
    >
      {/* The drawer is mounted outside the page's boundary: an
          alert failing to render must not unmount the app. */}
      {alertId && (
        <ErrorBoundary
          label="this alert"
          resetKey={alertId}
          actions={
            <Button variant="outline" onClick={onClose}>
              Close
            </Button>
          }
        >
          <AlertDetailsContent
            id={alertId}
            close={onClose}
            // On the standalone page the link navigates on its own,
            // in drawer mode the drawer must be dismissed as well.
            onNavigate={__alertId ? undefined : close}
          />
        </ErrorBoundary>
      )}
    </Drawer>
  );
}

export function AlertDetailsContent({
  id,
  close,
  onNavigate,
}: {
  id: string;
  close: () => void;
  onNavigate?: () => void;
}) {
  const { data: alert } = useRead(
    "GetAlert",
    { id },
    { refetchInterval: 10_000 },
  );

  const inv = useInvalidate();
  const { mutate: closeAlert, isPending: closePending } = useWrite(
    "CloseAlert",
    {
      onSuccess: () => {
        inv(["ListAlerts"], ["GetAlert"]);
        notifications.show({ message: "Closed alert." });
        close();
      },
    },
  );

  if (!alert) {
    return <LoadingScreen mt="0" h="50vh" />;
  }

  return (
    <Stack gap="xl" m="md">
      {/** HEADER */}
      <Group justify="space-between">
        <Text fz="h1">{fmtAlertKind(alert.data.type)}</Text>
        <ActionIcon
          size="lg"
          variant="filled"
          color="red"
          onClick={close}
          aria-label="Close"
        >
          <ICONS.Clear size="1.3rem" />
        </ActionIcon>
      </Group>

      {/** DETAILS */}
      <Stack gap="sm">
        {/** RESOURCE / VERSION */}
        <Group gap="xs">
          <AlertTarget alert={alert} onClick={onNavigate} />
        </Group>

        {/** DATE / DURATION / COPY LINK */}
        <Group>
          <Group gap="xs" wrap="nowrap">
            <ICONS.Calendar size="1rem" />
            {fmtDateWithMinutes(new Date(alert.ts))}
          </Group>
          <Group gap="xs" wrap="nowrap">
            <Clock size="1rem" />
            {alert.resolved_ts
              ? fmtDuration(alert.ts, alert.resolved_ts)
              : "ongoing"}
          </Group>
          <CopyButton
            content={`${location.origin}/alerts/${alert._id?.$oid}`}
            icon={<Link2 size="1rem" />}
            label="shareable link"
          />
        </Group>

        {alert.data.type === "JobFailed" && alert.data.data.update_id && (
          <Button
            component={Link}
            to={`/updates/${alert.data.data.update_id}`}
            onClick={onNavigate}
            leftSection={<ICONS.Update size="1rem" />}
            w="fit-content"
          >
            Show the log
          </Button>
        )}

        {!alert.resolved && (
          <Group>
            <ConfirmButton
              icon={<ICONS.Delete size="1rem" />}
              onClick={() => {
                const alertId = alert._id?.$oid;
                if (alertId) closeAlert({ id: alertId });
              }}
              loading={closePending}
              confirmProps={{ variant: "filled", color: "red" }}
            >
              Close Alert
            </ConfirmButton>
            <Text c="dimmed" size="sm">
              {alert.data.type === "JobFailed"
                ? "A new one opens when the job fails again."
                : "A new one opens if its cause is still there."}
            </Text>
          </Group>
        )}
      </Stack>

      {/** Alert data */}
      <Stack gap="sm">
        {alertFacts(alert.data).map(({ label, value }) => (
          <Stack key={label} gap="0">
            <Text c="dimmed" size="sm">
              {label}
            </Text>
            <Text style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>
              {value}
            </Text>
          </Stack>
        ))}
      </Stack>
    </Stack>
  );
}
