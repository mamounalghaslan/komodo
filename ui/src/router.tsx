import { lazy } from "react";
import {
  BrowserRouter,
  Navigate,
  Outlet,
  Route,
  Routes,
  useLocation,
} from "react-router-dom";
import { Center, Loader, Stack, Text } from "@mantine/core";
import { LoadingScreen, useAuthState, useResetOnUserChange } from "mogh_ui";
import { type RequestError } from "komodo_client";
import { isRefusedToken, sendableJwt, useJwt, useUser } from "@/lib/hooks";
import App from "@/app";
import ResourceNotFound from "@/resources/not-found";

const Login = lazy(() => import("@/pages/login"));
const UserDisabled = lazy(() => import("@/pages/user-disabled"));
const Settings = lazy(() => import("@/pages/settings"));
const Updates = lazy(() => import("@/pages/updates"));
const Update = lazy(() => import("@/pages/update"));
const Alerts = lazy(() => import("@/pages/alerts"));
const Alert = lazy(() => import("@/pages/alert"));
const Resource = lazy(() => import("@/pages/resource"));
const Dashboard = lazy(() => import("@/pages/stats"));
const Containers = lazy(() => import("@/pages/containers"));
const Inventory = lazy(() => import("@/pages/inventory"));
const Cleanup = lazy(() => import("@/pages/cleanup"));
const Container = lazy(() => import("@/pages/docker/container"));
const Image = lazy(() => import("@/pages/docker/image"));
const Network = lazy(() => import("@/pages/docker/network"));
const Volume = lazy(() => import("@/pages/docker/volume"));

export const Router = () => {
  // Drop the previous user's cached data when this tab's user changes,
  // also on a sign out in another tab.
  useResetOnUserChange();
  // Handle exchange token loop to avoid showing login flash
  const { jwt_redeem_ready, passkey_pending, totp } = useAuthState();

  if (jwt_redeem_ready) {
    return <LoadingScreen />;
  }

  if (passkey_pending || totp) {
    return <Login passkeyIsPending={passkey_pending} totpIsPending={totp} />;
  }

  return (
    <BrowserRouter>
      <Routes>
        <Route path="login" element={<Login />} />
        <Route element={<RequireAuth />}>
          <Route path="/" element={<App />}>
            <Route path="" element={<Dashboard />} />
            <Route path="settings" element={<Settings />} />
            {/* The user menu's link */}
            <Route
              path="profile"
              element={<Navigate to="/settings?tab=Account" replace />}
            />
            <Route path="containers" element={<Containers />} />
            {/* Keyed: the filters of one don't fit the other */}
            <Route
              path="images"
              element={<Inventory key="Image" kind="Image" />}
            />
            <Route
              path="volumes"
              element={<Inventory key="Volume" kind="Volume" />}
            />
            <Route path="cleanup" element={<Cleanup />} />
            <Route path="updates">
              <Route path="" element={<Updates />} />
              <Route path=":id" element={<Update />} />
            </Route>
            <Route path="alerts">
              <Route path="" element={<Alerts />} />
              <Route path=":id" element={<Alert />} />
            </Route>
            <Route path="servers" element={<Navigate to="/" replace />} />
            <Route path="stats" element={<Navigate to="/" replace />} />
            <Route path=":type">
              <Route path="" element={<ResourceNotFound type={undefined} />} />
              <Route path=":id" element={<Resource />} />
              <Route path=":id/container/:container" element={<Container />} />
              <Route path=":id/network/:network" element={<Network />} />
              <Route path=":id/image/:image" element={<Image />} />
              <Route path=":id/volume/:volume" element={<Volume />} />
            </Route>
          </Route>
        </Route>
      </Routes>
    </BrowserRouter>
  );
};

const RequireAuth = () => {
  const { data: user, error, failureCount, failureReason } = useUser();
  // Reactive: a sign out in another tab leaves at once.
  const jwt = useJwt();
  const location = useLocation();

  // Only a token Core refused (401 / 403) needs logging in again.
  // It isn't sent again (see `useUser`).
  if (!sendableJwt(jwt) || isRefusedToken(error)) {
    // Back to the same url after logging in, fragment included
    // (eg. the filters kept there), like mogh_ui's reauthentication.
    const backto = location.pathname + location.search + location.hash;
    if (backto === "/") {
      return <Navigate to="/login" replace />;
    }
    return (
      <Navigate to={`/login?backto=${encodeURIComponent(backto)}`} replace />
    );
  }

  // Any other failure isn't a login issue (eg. Core restarting behind
  // a proxy, which answers 502 / 503 / 504 meanwhile, or the network):
  // `useUser` retries until Core answers, wait for it. A user already
  // loaded stays on the page through a single failure (the next try
  // is 2s later), so a blip doesn't unmount it.
  const failure = failureReason ?? error;
  if (!user || (failure && failureCount >= 2)) {
    return <WaitingForCore failure={failure} />;
  }

  if (!user.enabled) {
    return <UserDisabled />;
  }

  return <Outlet />;
};

/** The longest part of Core's (or a proxy's) error shown while waiting. */
const MAX_FAILURE_LENGTH = 200;

/** The spinner shown until Core answers, with why it hasn't yet. */
const WaitingForCore = ({ failure }: { failure: unknown }) => {
  if (!failure) return <LoadingScreen />;
  const { status, result } = failure as Partial<RequestError>;
  let detail: string;
  if (status === 1) {
    detail = "Core can't be reached.";
  } else if (typeof result?.error === "string" && result.error) {
    detail =
      result.error.length > MAX_FAILURE_LENGTH
        ? result.error.slice(0, MAX_FAILURE_LENGTH) + "..."
        : result.error;
  } else {
    detail = "Core didn't answer.";
  }
  return (
    <Center mt="30vh" px="md">
      <Stack align="center" gap="sm" maw={480}>
        <Loader size="xl" />
        <Stack align="center" gap="0">
          <Text fw={500} mt="sm">
            Waiting for Komodo Core
          </Text>
          <Text
            c="dimmed"
            fz="sm"
            ta="center"
            style={{ overflowWrap: "anywhere" }}
          >
            {detail}
          </Text>
        </Stack>
      </Stack>
    </Center>
  );
};
