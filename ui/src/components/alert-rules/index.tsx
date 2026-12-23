import { Stack } from "@mantine/core";
import AlertDestinations from "./destinations";
import GlobalLimits from "./global-limits";
import ServerRules from "./server-rules";

/** When a disk alert opens, and where it is sent. */
export default function AlertRules() {
  return (
    <Stack gap="xl">
      <GlobalLimits />
      <ServerRules />
      <AlertDestinations />
    </Stack>
  );
}
