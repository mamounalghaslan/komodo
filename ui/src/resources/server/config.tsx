import {
  useWrite,
  useLocalDraft,
  useCanWrite,
  useRead,
  requestErrorMessage,
} from "@/lib/hooks";
import {
  DiskRuleModeControl,
  draftLimits,
  LimitsDraft,
  Percent,
  ruleOfMode,
} from "@/components/disk-rule";
import { useFullServer } from ".";
import { ReactNode, useEffect, useState } from "react";
import { Types } from "komodo_client";
import { Config, ConfigInput, ConfigItem, ConfigList } from "mogh_ui";
import { ConfirmButton } from "mogh_ui";
import { ICONS } from "@/lib/icons";
import { Group, Text } from "@mantine/core";
import { useIsServerAvailable } from "./hooks";
import ConfigMaintenanceWindows from "@/components/maintenance-windows";
import { PostQuantumEnrollment } from "@/components/post-quantum-enrollment";
import {
  PERIPHERY_PUBLIC_KEY_DESCRIPTION,
  pinnedPublicKey,
  removesPostQuantumKey,
  savedPostQuantumKey,
} from "@/lib/server-identity";

export default function ServerConfig({
  id,
  titleOther,
}: {
  id: string;
  titleOther: ReactNode;
}) {
  const canWrite = useCanWrite();
  const isAvailable = useIsServerAvailable(id);

  const server = useFullServer(id);
  const config = server?.config;
  const [publicKey, setPublicKey] = useState("");
  // With the post-quantum key pinned with it, as it is saved.
  const pinned = pinnedPublicKey(server?.info);
  // The saved key's enrollment, while the field holds that key.
  const postQuantum = savedPostQuantumKey(server?.info, publicKey);

  // Also when the key is cleared elsewhere: the field would show the
  // old one as if it were typed here, with Save enabled.
  useEffect(() => setPublicKey(pinned), [pinned]);
  const [update, setUpdate] = useLocalDraft<Partial<Types.ServerConfig>>({
    key: `server-${id}-update-v1`,
    defaultValue: {},
    readOnly: !canWrite,
  });

  // Also shown at the disk rule, which is what Core may refuse.
  const [error, setError] = useState<string>();
  const { mutateAsync } = useWrite("UpdateServer", {
    onSuccess: () => setError(undefined),
    onError: (e) => setError(requestErrorMessage(e)),
  });
  const { mutate: updatePublicKey, isPending: updatePublicPending } = useWrite(
    "UpdateServerPublicKey",
  );
  const { mutate: rotate, isPending: rotatePending } =
    useWrite("RotateServerKeys");

  if (!config) return null;

  const disabled = !canWrite;
  const address = update.address ?? config.address;
  const tlsAddress = !!address && !address.startsWith("ws://");

  return (
    <Config
      titleOther={titleOther}
      disabled={disabled}
      original={config}
      update={update}
      setUpdate={setUpdate}
      onSave={() => mutateAsync({ id, config: update })}
      groups={{
        "": [
          {
            label: "Enabled",
            labelHidden: true,
            fields: {
              enabled: {
                description:
                  "Whether Komodo connects to this server, and watches it.",
              },
            },
          },
          {
            label: "Auth",
            labelHidden: true,
            fields: {
              enabled: () => (
                <ConfigInput
                  label="Agent Public Key"
                  description={PERIPHERY_PUBLIC_KEY_DESCRIPTION}
                  placeholder="custom-public-key"
                  value={publicKey}
                  onValueChange={(publicKey) => setPublicKey(publicKey)}
                  inputProps={{
                    description: postQuantum !== undefined && (
                      <PostQuantumEnrollment fingerprint={postQuantum} />
                    ),
                    // The badge is a div, under the input.
                    descriptionProps: { component: "div" },
                    inputWrapperOrder: ["input", "description", "error"],
                  }}
                  inputRight={
                    !disabled && (
                      // Level with the input, which has the badge
                      // under it: centered, the buttons sit lower.
                      <Group style={{ alignSelf: "flex-start" }}>
                        <ConfirmButton
                          icon={<ICONS.Save size="1rem" />}
                          maw="120px"
                          onClick={() =>
                            updatePublicKey({
                              server: id,
                              public_key: publicKey,
                              // The fingerprint was taken out of
                              // the field: Core keeps the
                              // post-quantum key otherwise.
                              remove_post_quantum: removesPostQuantumKey(
                                pinned,
                                publicKey,
                              ),
                            })
                          }
                          loading={updatePublicPending}
                          disabled={publicKey === pinned}
                        >
                          Save
                        </ConfirmButton>
                        <ConfirmButton
                          icon={<ICONS.RotateKey size="1rem" />}
                          maw="120px"
                          onClick={() => rotate({ server: id })}
                          loading={rotatePending}
                          disabled={!isAvailable}
                        >
                          Rotate
                        </ConfirmButton>
                      </Group>
                    )
                  }
                  disabled={disabled}
                />
              ),
              auto_rotate_keys: {
                description: "Include this server in the daily key rotation.",
              },
            },
          },
          {
            label: "Address",
            labelHidden: true,
            fields: {
              address: {
                description:
                  "Where the agent answers in your network. Empty when the agent connects to Core.",
                placeholder: "12.34.56.78:8120",
              },
              insecure_tls: {
                hidden: !tlsAddress,
                label: "Insecure TLS",
                description: "Don't check the agent's TLS certificate.",
              },
              external_address: {
                description:
                  "Optional. The address of the server used in container links, if different than the Address.",
                placeholder: "my.server.int",
              },
              region: {
                description:
                  "Optional. Attach a region to the server for visual grouping.",
                placeholder: "Configure Region",
              },
            },
          },
          {
            label: "Links",
            labelHidden: true,
            fields: {
              links: (values, set) => (
                <ConfigList
                  label="Links"
                  addLabel="Add Link"
                  description="Add quick links in the resource header"
                  field="links"
                  values={values ?? []}
                  set={set}
                  disabled={disabled}
                  placeholder="https://my.server.int"
                />
              ),
            },
          },
          {
            label: "Disks",
            labelHidden: true,
            fields: {
              ignore_mounts: (values, set) => (
                <ConfigList
                  description="If undesired disk mount points are coming through in server stats, filter them out here."
                  label="Ignore Disks"
                  field="ignore_mounts"
                  values={values ?? []}
                  set={set}
                  disabled={disabled}
                  placeholder="/path/to/disk"
                />
              ),
            },
          },
          {
            label: "Monitoring",
            labelHidden: true,
            fields: {
              stats_monitoring: {
                label: "System Stats Monitoring",
                description:
                  "Whether to store historical CPU, RAM, and disk usage.",
              },
            },
          },
        ],
        alerts: [
          {
            label: "Disk",
            labelHidden: true,
            fields: {
              disk_alerts: (rule, set) => (
                <DiskRule
                  rule={rule ?? { type: "Global" }}
                  onChange={(disk_alerts) => {
                    setError(undefined);
                    set({ disk_alerts });
                  }}
                  disabled={disabled}
                  error={update.disk_alerts && error}
                />
              ),
            },
          },
          {
            label: "Offline",
            labelHidden: true,
            fields: {
              send_unreachable_alerts: {
                label: "Server offline",
                description:
                  "Send an alert when this server hasn't answered for 3 minutes, unless this is off for all servers on the Alerts page.",
              },
            },
          },
          {
            label: "Maintenance",
            description: (
              <>
                Configure maintenance windows to temporarily disable alerts
                during scheduled maintenance periods. When a maintenance window
                is active, alerts from this server will be suppressed.
              </>
            ),
            fields: {
              maintenance_windows: (values, set) => {
                return (
                  <ConfigMaintenanceWindows
                    windows={values ?? []}
                    onUpdate={(maintenance_windows) =>
                      set({ maintenance_windows })
                    }
                    disabled={disabled}
                  />
                );
              },
            },
          },
        ],
      }}
    />
  );
}

/** Which disk limits the server follows. */
function DiskRule({
  rule,
  onChange,
  disabled,
  error,
}: {
  rule: Types.DiskAlertRule;
  onChange: (rule: Types.DiskAlertRule) => void;
  disabled: boolean;
  error: string | undefined;
}) {
  const global = useRead("GetMonitorSettings", {}).data?.disk;
  const limits = rule.type === "Custom" ? rule.params : global;
  // Own limits as they are typed: an emptied input stays empty. Only
  // while they are what the config has, which "Reset" changes too.
  const [draft, setDraft] = useState<LimitsDraft>();
  const typed = draft && draftLimits(draft);
  const own =
    draft &&
    rule.type === "Custom" &&
    typed?.warning === rule.params.warning &&
    typed.critical === rule.params.critical
      ? draft
      : limits;
  const edit = (change: Partial<LimitsDraft>) => {
    if (!own) return;
    const draft = { ...own, ...change };
    setDraft(draft);
    onChange({ type: "Custom", params: draftLimits(draft) });
  };
  return (
    <ConfigItem
      label="Disk rule"
      description="This server follows the global rule on the Alerts page until you change it here."
    >
      {limits && own && (
        <Group align="end">
          <DiskRuleModeControl
            value={rule.type}
            onChange={(mode) => onChange(ruleOfMode(mode, limits))}
            disabled={disabled}
          />
          {rule.type !== "Off" && (
            <>
              <Percent
                label="Warn above"
                value={own.warning}
                onChange={(warning) => edit({ warning })}
                disabled={disabled || rule.type === "Global"}
              />
              <Percent
                label="Critical above"
                value={own.critical}
                onChange={(critical) => edit({ critical })}
                disabled={disabled || rule.type === "Global"}
              />
            </>
          )}
        </Group>
      )}
      {error && (
        <Text c="red" role="alert">
          {error}
        </Text>
      )}
    </ConfigItem>
  );
}
