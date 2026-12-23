import {
  useWebhookIdOrName,
  useWebhookIntegrations,
  WebhookIdOrName,
  WebhookIntegration,
} from "@/lib/hooks";
import { ConfigItem, ConfigItemProps } from "mogh_ui";
import { Select, Stack } from "@mantine/core";

export interface WebhookBuilderProps extends Omit<ConfigItemProps, "children"> {
  gitProvider: string;
}

export default function WebhookBuilder({
  gitProvider,
  ...itemProps
}: WebhookBuilderProps) {
  const { setIntegration, getIntegration } = useWebhookIntegrations();
  const [idOrName, setIdOrName] = useWebhookIdOrName();
  return (
    <ConfigItem {...itemProps}>
      <Stack gap="xs">
        <Select
          label="Auth style?"
          value={getIntegration(gitProvider)}
          onChange={(integration) =>
            integration &&
            setIntegration(gitProvider, integration as WebhookIntegration)
          }
          data={["Github", "Gitlab"]}
          w={{ base: "100%", sm: 200 }}
        />
        <Select
          label="Resource Id or Name?"
          value={idOrName}
          onChange={(value) => value && setIdOrName(value as WebhookIdOrName)}
          data={["Id", "Name"]}
          w={{ base: "100%", sm: 200 }}
        />
      </Stack>
    </ConfigItem>
  );
}
