import { Alert, Box, Stack } from "@mantine/core";
import { LoginPage, useLoginOptions } from "mogh_ui";
import { LogoAnimation } from "@/components/logo";
import { useIsAuthenticated, useUserInvalidate } from "@/lib/hooks";
import { logoFile } from "@/lib/logo";
import classes from "./login.module.scss";

export default function Login(props: {
  passkeyIsPending?: boolean;
  totpIsPending?: boolean;
}) {
  const userInvalidate = useUserInvalidate();
  const alreadyLoggedIn = useIsAuthenticated();
  // Core lets nobody but the first account sign up, the admin.
  const firstStart = useLoginOptions().data?.registration_disabled === false;
  return (
    // From the top, not centered: the logo stays where it is when the
    // fields come in below it.
    <Stack align="center" gap="lg" pt="max(1rem, 16vh)" pb="xl">
      <LogoAnimation />
      {firstStart && (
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
      )}
      <Box className={classes.box}>
        <LoginPage
          {...props}
          alreadyLoggedIn={alreadyLoggedIn}
          // The logo above is the name, also for a screen reader. The
          // box's own small icon is hidden (login.module.scss).
          appName=""
          iconLink={logoFile("light")}
          iconLinkAlt=""
          // Only shown without a way to log in, and the password is always one.
          exampleConfigLink=""
          onLogin={userInvalidate}
        />
      </Box>
    </Stack>
  );
}
