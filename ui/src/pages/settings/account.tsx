import LoginRecordsTable from "@/components/login-records/table";
import { useUser } from "@/lib/hooks";
import { userPasswordSet } from "@/lib/utils";
import { Stack } from "@mantine/core";
import { AuthProfileSections } from "mogh_ui";

/** How the user logs in, and when they did. */
export default function AccountSettings() {
  const { data: user, refetch } = useUser();
  if (!user) return null;
  return (
    <Stack gap="xl">
      <AuthProfileSections
        user={{
          username: user.username,
          passwordSet: userPasswordSet(user),
          totpEnrolled: !!user.totp?.confirmed_at,
          passkeyEnrolled: !!user.passkey?.created_at,
          externalSkip2fa: !!user.external_skip_2fa,
          linkedLogins: user.external_logins ?? [],
        }}
        refetchUser={refetch}
      />
      <LoginRecordsTable
        title="Recent logins"
        titleFz="h3"
        user={user._id?.$oid}
        withBorder
      />
    </Stack>
  );
}
