import { useCanWrite, useRead, useWrite } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { Stack, Switch } from "@mantine/core";
import { Types } from "komodo_client";
import { Section } from "mogh_ui";

/** The alerts which are only on or off. */
export default function OtherAlerts() {
  const settings = useRead("GetMonitorSettings", {}).data;
  return (
    <Section
      withBorder
      title="Other alerts"
      titleFz="h3"
      icon={<ICONS.Alert size="1.2rem" />}
    >
      {settings && (
        <Stack>
          <AlertSwitch
            alert={Types.AlertSwitch.ServerOffline}
            label="Server offline"
            description="When a server hasn't answered for 3 minutes. A server can be left out in its config."
            saved={settings.alert_server_offline}
          />
          <AlertSwitch
            alert={Types.AlertSwitch.JobFailed}
            label="Backup or key rotation failed"
            description="After every failed run, until one works again."
            saved={settings.alert_job_failed}
          />
        </Stack>
      )}
    </Section>
  );
}

function AlertSwitch({
  alert,
  label,
  description,
  saved,
}: {
  alert: Types.AlertSwitch;
  label: string;
  description: string;
  saved: boolean;
}) {
  const canWrite = useCanWrite();
  const { mutate, isPending } = useWrite("UpdateAlertSwitch");
  return (
    <Switch
      label={label}
      description={description}
      checked={saved}
      onChange={(e) => mutate({ alert, enabled: e.currentTarget.checked })}
      disabled={!canWrite || isPending}
    />
  );
}
