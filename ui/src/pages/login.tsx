import { Alert, Center } from "@mantine/core";
import { LoginPage, useLoginOptions } from "mogh_ui";
import { useScheme } from "@/components/logo";
import { useIsAuthenticated, useUserInvalidate } from "@/lib/hooks";
import { logoFile } from "@/lib/logo";

export default function Login(props: {
  passkeyIsPending?: boolean;
  totpIsPending?: boolean;
}) {
  const userInvalidate = useUserInvalidate();
  const alreadyLoggedIn = useIsAuthenticated();
  // Core lets nobody but the first account sign up, the admin.
  const firstStart = useLoginOptions().data?.registration_disabled === false;
  return (
    <>
      {firstStart && (
        <Center mt="xl">
          <Alert
            color="blue"
            title="There is no account yet"
            miw={{ base: "95vw", xs: "530px" }}
            maw={{ base: "95vw", xs: "530px" }}
          >
            Choose a username and a password, and press Sign Up: this creates
            the admin, the only account. The password needs at least 8
            characters, unless the config sets another minimum.
          </Alert>
        </Center>
      )}
      <LoginPage
        {...props}
        alreadyLoggedIn={alreadyLoggedIn}
        appName="Tegu"
        iconLink={logoFile(useScheme())}
        iconLinkAlt=""
        // Only shown without a way to log in, and the password is always one.
        exampleConfigLink=""
        onLogin={userInvalidate}
      />
    </>
  );
}
