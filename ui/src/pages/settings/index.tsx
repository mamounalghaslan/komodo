import { useSetTitle, useTabParam } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { MobileFriendlyTabs, Page } from "mogh_ui";
import AccountSettings from "./account";
import JobSettings from "./jobs";
import ServerSettings from "./servers";

export default function Settings() {
  useSetTitle("Settings");
  const [tab, setTab] = useTabParam(["Servers", "Jobs", "Account"]);
  return (
    <Page title="Settings" icon={ICONS.Settings} mb="30vh">
      <MobileFriendlyTabs
        value={tab}
        onValueChange={setTab}
        tabs={[
          {
            value: "Servers",
            icon: ICONS.Server,
            content: <ServerSettings />,
          },
          { value: "Jobs", icon: ICONS.Schedule, content: <JobSettings /> },
          { value: "Account", icon: ICONS.User, content: <AccountSettings /> },
        ]}
      />
    </Page>
  );
}
