import React from "react";
import ReactDOM from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { WebsocketProvider } from "@/lib/socket";
import { Router } from "@/router";
import { setAuthUrl, ThemeProvider } from "mogh_ui";
import { Notifications, notifications } from "@mantine/notifications";
import { withPlainErrors } from "@/lib/plain-errors";
import { clearLocalDrafts } from "@/lib/utils";
import { clearStaleViewKeys } from "@/lib/tabs";

import "@mantine/core/styles.css";
// ‼️ import extra package styles after core package styles
import "@mantine/notifications/styles.css";
import "@mantine/spotlight/styles.css";
// Import local css after to avoid mantine default body color flash.
import "./fonts.scss";
import "./index.scss";
// Import mogh_ui scss
import "mogh_ui/index.scss";

// Drafts are stored under their user (`useLocalDraft`). The ones stored
// before that don't tell whose they are: drop them rather than show them
// to whoever signs in.
clearLocalDrafts({ unscopedOnly: true });

// Tab views are remembered per page kind now: drop the per entity keys
// earlier versions left (one for each container ever opened).
try {
  clearStaleViewKeys(localStorage);
} catch {
  // storage unavailable
}

export const TEGU_BASE_URL =
  import.meta.env.VITE_TEGU_HOST || location.origin;
const client = new QueryClient({
  defaultOptions: { queries: { retry: false } },
});

// Also the ones mogh_ui shows, about the login and the account.
Object.assign(notifications, { show: withPlainErrors(notifications.show) });

setAuthUrl(TEGU_BASE_URL + "/auth");

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <QueryClientProvider client={client}>
      <WebsocketProvider>
        <ThemeProvider>
          <Router />
          <Notifications />
        </ThemeProvider>
      </WebsocketProvider>
    </QueryClientProvider>
  </React.StrictMode>,
);
