import { Stack } from "@mantine/core";
import AlertDestinations from "./destinations";
import GlobalLimits from "./global-limits";
import OtherAlerts from "./other-alerts";
import ServerRules from "./server-rules";

/** When an alert opens, and where it is sent. */
export default function AlertRules() {
  return (
    <Stack gap="xl">
      <GlobalLimits />
      <ServerRules />
      <OtherAlerts />
      <AlertDestinations />
    </Stack>
  );
}
