import { requestErrorMessage } from "@/lib/hooks";
import { plainMessage } from "@/lib/plain-errors";
import {
  Alert,
  Box,
  Button,
  Center,
  Group,
  Loader,
  Modal,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { notifications } from "@mantine/notifications";
import { MoghAuth } from "komodo_client";
import { Check, Copy, RotateCcwKey, Trash } from "lucide-react";
import {
  ConfirmModal,
  copyToClipboard,
  CopyButton,
  HoldOpen,
  RevealOnce,
  useHoldOpen,
  useManageAuth,
} from "mogh_ui";
import { useState } from "react";
import classes from "./enroll-totp.module.scss";

/** What an app takes which can't scan the QR code (`otpauth://`). */
const secretOf = (uri: string) =>
  new URL(uri).searchParams.get("secret") ?? uri;

/**
 * Sets up the codes of an authenticator app as the second factor, or
 * switches them off. In place of mogh_ui's `EnrollTotp`: Core forgets
 * the QR code with the first code it checks, right or wrong, and its
 * dialog kept showing the forgotten one, which then took no code at
 * all. This one goes on with a new QR code, and says so.
 */
export default function EnrollTotp({
  userInvalidate,
  passkeyEnrolled,
  totpEnrolled,
}: {
  userInvalidate: () => void;
  passkeyEnrolled: boolean;
  totpEnrolled: boolean;
}) {
  const [opened, setOpened] = useState(false);
  const [qr, setQr] = useState<{ uri: string; png: string }>();
  const [code, setCode] = useState("");
  /** Why there is another QR code than before. */
  const [renewed, setRenewed] = useState<string>();
  const [error, setError] = useState<string>();
  const [recovery, setRecovery] = useState<string[]>();
  // While the recovery codes show: they can't be shown again.
  const { held, setHeld } = useHoldOpen();

  const { mutate: sendBegin } = useManageAuth("BeginTotpEnrollment", {
    onSuccess: ({ uri, png }) => setQr({ uri, png }),
    onError: (e) => setError(requestErrorMessage(e)),
  });
  const begin = () => {
    setQr(undefined);
    setCode("");
    setError(undefined);
    sendBegin({});
  };

  const { mutate: confirm, isPending: confirming } = useManageAuth(
    "ConfirmTotpEnrollment",
    {
      onSuccess: ({ recovery_codes }) => {
        setRecovery(recovery_codes);
        userInvalidate();
      },
      onError: (e) => {
        // On the way to the login page.
        if (MoghAuth.isReauthenticationRequired(e)) return;
        setRenewed(plainMessage(requestErrorMessage(e)));
        begin();
      },
    },
  );

  const { mutateAsync: unenroll, isPending: unenrolling } = useManageAuth(
    "UnenrollTotp",
    {
      onSuccess: () => {
        userInvalidate();
        notifications.show({
          message: "The authenticator app is no longer asked for.",
          color: "green",
        });
      },
    },
  );

  const open = () => {
    setRecovery(undefined);
    setRenewed(undefined);
    setOpened(true);
    begin();
  };
  const close = () => {
    setOpened(false);
    setQr(undefined);
    setRecovery(undefined);
  };

  return (
    <>
      {/* Also once enrolled: the recovery codes have to stay on screen
          after the user counts as that. */}
      <Modal
        opened={opened}
        onClose={close}
        title={recovery ? "Save the recovery codes" : "Set up 2FA codes"}
        size="lg"
        // A stray click or Escape doesn't lose the recovery codes.
        closeOnClickOutside={!held}
        closeOnEscape={!held}
        withCloseButton={!held}
      >
        <HoldOpen.Provider value={setHeld}>
          {recovery ? (
            <Box className={classes.codes}>
              <RevealOnce
                confirmSaved
                message="Each recovery code logs in once in place of a code from the authenticator app. They can't be shown again."
                values={recovery.map((code, i) => ({
                  label: `Code ${i + 1}`,
                  value: code,
                  monospace: true,
                }))}
                onDone={close}
              >
                <Button
                  variant="default"
                  leftSection={<Copy size="1rem" />}
                  onClick={() =>
                    copyToClipboard(recovery.join("\n"), "the recovery codes")
                  }
                >
                  Copy all
                </Button>
              </RevealOnce>
            </Box>
          ) : (
            <Stack
              component="form"
              onSubmit={(e) => {
                e.preventDefault();
                if (qr && code.length === 6 && !confirming) confirm({ code });
              }}
            >
              {renewed && (
                <Alert
                  color="yellow"
                  title={renewed}
                  // Yellow on light yellow is hard to read.
                  styles={{ title: { color: "var(--mantine-color-text)" } }}
                >
                  Each QR code can be tried once, so here is a new one. Delete
                  the entry of the old one in your authenticator app, and scan
                  this one.
                </Alert>
              )}
              {error ? (
                // Eg. too many tries: not a loader which never ends.
                <>
                  <Alert color="red" title="2FA can't be set up now">
                    {error}
                  </Alert>
                  <Group justify="flex-end">
                    <Button variant="default" onClick={begin}>
                      Try again
                    </Button>
                  </Group>
                </>
              ) : !qr ? (
                <Center h={250}>
                  <Loader />
                </Center>
              ) : (
                <>
                  <Text>
                    Scan this QR code with your authenticator app, and enter the
                    6 digit code it shows.
                  </Text>
                  <Center>
                    <img
                      width={250}
                      height={250}
                      src={"data:image/png;base64," + qr.png}
                      alt="QR code"
                    />
                  </Center>
                  <Group align="end" gap="sm" wrap="nowrap">
                    {/* Selectable where the clipboard can't be written. */}
                    <TextInput
                      label="Or enter this key in the app"
                      value={secretOf(qr.uri)}
                      readOnly
                      flex={1}
                    />
                    <CopyButton content={secretOf(qr.uri)} label="the key" />
                  </Group>
                  <TextInput
                    label="Code"
                    value={code}
                    onChange={(e) => setCode(e.target.value.trim())}
                    autoComplete="one-time-code"
                    inputMode="numeric"
                    autoFocus
                  />
                  <Group justify="flex-end">
                    <Button
                      type="submit"
                      disabled={code.length !== 6}
                      leftSection={<Check size="1rem" />}
                      loading={confirming}
                    >
                      Confirm
                    </Button>
                  </Group>
                </>
              )}
            </Stack>
          )}
        </HoldOpen.Provider>
      </Modal>
      {!totpEnrolled && !passkeyEnrolled && (
        <Button
          leftSection={<RotateCcwKey size="1rem" />}
          variant="default"
          onClick={open}
          w={220}
        >
          Enroll TOTP 2FA
        </Button>
      )}
      {totpEnrolled && (
        <ConfirmModal
          confirmText="Unenroll"
          icon={<Trash size="1rem" />}
          loading={unenrolling}
          onConfirm={() => unenroll({})}
          targetProps={{ c: "bw", w: 220 }}
          confirmProps={{ variant: "filled", color: "red" }}
        >
          Unenroll TOTP 2FA
        </ConfirmModal>
      )}
    </>
  );
}
