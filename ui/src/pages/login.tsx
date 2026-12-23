import { LoginPage } from "mogh_ui";
import { useIsAuthenticated, useUserInvalidate } from "@/lib/hooks";

export default function Login(props: {
  passkeyIsPending?: boolean;
  totpIsPending?: boolean;
}) {
  const userInvalidate = useUserInvalidate();
  const alreadyLoggedIn = useIsAuthenticated();
  return (
    <LoginPage
      {...props}
      alreadyLoggedIn={alreadyLoggedIn}
      appName="KOMODO"
      iconLink="/mogh-512x512.png"
      iconLinkAlt="Komodo"
      exampleConfigLink="/login-config.txt"
      onLogin={userInvalidate}
    />
  );
}
