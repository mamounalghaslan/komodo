// The titles and texts of the notifications about a failed request, as
// a person reads them. mogh_ui's (the login, the account) name the
// request which failed ("Manage auth request UpdatePassword failed")
// and point to the console of the browser.
//
// No `@/` imports: `node --test src/lib/plain-errors.test.mjs` loads
// this file directly.

const TITLES: Record<string, string> = {
  LoginLocalUser: "Login failed",
  SignUpLocalUser: "Sign up failed",
  CompletePasskeyLogin: "The passkey was not accepted",
  CompleteTotpLogin: "The code was not accepted",
  CompleteTotpRecoveryLogin: "The recovery code was not accepted",
  UpdateUsername: "The username was not changed",
  UpdatePassword: "The password was not changed",
  BeginTotpEnrollment: "Setting up 2FA failed",
  ConfirmTotpEnrollment: "The code was not accepted",
  UnenrollTotp: "2FA was not switched off",
  BeginPasskeyEnrollment: "Setting up the passkey failed",
  ConfirmPasskeyEnrollment: "Setting up the passkey failed",
  UnenrollPasskey: "The passkey was not removed",
};

/** `TestAlerter`: "Test alert destination". */
function requestWords(request: string) {
  const words = request
    .replace("Alerter", "AlertDestination")
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** Any other title stays as it is. */
export function plainTitle(title: string) {
  const request =
    /^(?:Login|Manage auth|Write|Execute) request (\w+) failed$/.exec(
      title,
    )?.[1];
  if (!request) return title;
  return TITLES[request] ?? `${requestWords(request)} failed`;
}

/**
 * The browser made or gave no passkey. It doesn't tell whether that
 * was a cancelled dialog, or an address it allows none on.
 */
const NO_PASSKEY =
  "Try again. If that doesn't help, the browser may not allow passkeys here: they need https, and the address set as KOMODO_HOST.";

/** Any other text stays as it is. */
export function plainMessage(message: string, title?: string) {
  if (message === "See console for details") {
    return title?.endsWith("passkey") ? NO_PASSKEY : "Try again.";
  }
  return message
    .replace(/ \| See console for details$/, "")
    .replace(/ Please try BeginTotpEnrollment flow again\./g, "");
}

/** `notifications.show` of Mantine, with the texts above. */
export function withPlainErrors<
  Data extends { title?: unknown; message?: unknown },
  Rest extends unknown[],
  Result,
>(show: (data: Data, ...rest: Rest) => Result) {
  return (data: Data, ...rest: Rest) =>
    show(
      {
        ...data,
        ...(typeof data.title === "string" && {
          title: plainTitle(data.title),
        }),
        ...(typeof data.message === "string" && {
          message: plainMessage(
            data.message,
            typeof data.title === "string" ? data.title : undefined,
          ),
        }),
      },
      ...rest,
    );
}
