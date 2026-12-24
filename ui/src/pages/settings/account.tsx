import EnrollTotp from "@/components/enroll-totp";
import LoginRecordsTable from "@/components/login-records/table";
import { useUser, useWrite } from "@/lib/hooks";
import { ICONS } from "@/lib/icons";
import { clearLocalDrafts, userPasswordSet } from "@/lib/utils";
import {
  ActionIcon,
  Group,
  PasswordInput,
  Stack,
  Text,
  TextInput,
} from "@mantine/core";
import { notifications } from "@mantine/notifications";
import { MoghAuth } from "komodo_client";
import { Lock, LogOut, Save } from "lucide-react";
import {
  ConfirmButton,
  EnrollPasskey,
  Section,
  useLoginOptions,
  useManageAuth,
} from "mogh_ui";
import { ReactNode, useEffect, useState } from "react";

/** How the admin logs in, and when they did. */
export default function AccountSettings() {
  const { data: user, refetch } = useUser();
  const local = useLoginOptions().data?.local;
  if (!user) return null;
  const secondFactor = {
    userInvalidate: refetch,
    totpEnrolled: !!user.totp?.confirmed_at,
    passkeyEnrolled: !!user.passkey?.created_at,
  };
  return (
    <Stack gap="xl">
      <Section
        title="Login"
        titleFz="h3"
        icon={<ICONS.Key size="1.2rem" />}
        withBorder
      >
        <Stack gap="sm">
          <Username username={user.username} refetch={refetch} />
          {local && <Password set={userPasswordSet(user)} refetch={refetch} />}
          <LogOutEverywhere />
        </Stack>
      </Section>
      <Section
        title="2FA"
        titleFz="h3"
        icon={<Lock size="1.2rem" />}
        withBorder
      >
        <Group>
          <EnrollPasskey {...secondFactor} />
          <EnrollTotp {...secondFactor} />
        </Group>
      </Section>
      <LoginRecordsTable userId={user._id?.$oid} />
    </Stack>
  );
}

function Username({
  username,
  refetch,
}: {
  username: string;
  refetch: () => void;
}) {
  const [draft, setDraft] = useState(username);
  // The saved name (or another tab's change) replaces the draft.
  useEffect(() => setDraft(username), [username]);
  const { mutate, isPending } = useManageAuth("UpdateUsername", {
    onSuccess: () => {
      notifications.show({ message: "Username updated.", color: "green" });
      refetch();
    },
  });
  const name = draft.trim();
  return (
    <SavedField
      label="Username"
      onSave={() => mutate({ username: name })}
      disabled={!name || name === username}
      loading={isPending}
    >
      <TextInput
        aria-label="Username"
        value={draft}
        onChange={(e) => setDraft(e.target.value)}
        autoComplete="username"
        w={250}
      />
    </SavedField>
  );
}

function Password({ set, refetch }: { set: boolean; refetch: () => void }) {
  const [password, setPassword] = useState("");
  // Typed twice: a typing error would lock the only account out.
  const [repeated, setRepeated] = useState("");
  const { mutate, isPending } = useManageAuth("UpdatePassword", {
    onSuccess: () => {
      notifications.show({ message: "Password updated.", color: "green" });
      setPassword("");
      setRepeated("");
      refetch();
    },
  });
  return (
    <SavedField
      label="Password"
      onSave={() => mutate({ password })}
      disabled={!password || repeated !== password}
      loading={isPending}
    >
      <PasswordInput
        aria-label="New Password"
        placeholder={set ? "Update password" : "Set password"}
        value={password}
        onChange={(e) => setPassword(e.target.value)}
        autoComplete="new-password"
        w={250}
      />
      {password && (
        <PasswordInput
          aria-label="Repeat the new password"
          placeholder="Repeat the new password"
          value={repeated}
          onChange={(e) => setRepeated(e.target.value)}
          error={
            // Not while the start of it is being typed.
            !password.startsWith(repeated) && "The passwords differ"
          }
          autoComplete="new-password"
          w={250}
        />
      )}
    </SavedField>
  );
}

function SavedField({
  label,
  onSave,
  disabled,
  loading,
  children,
}: {
  label: string;
  onSave: () => void;
  disabled: boolean;
  loading: boolean;
  children: ReactNode;
}) {
  return (
    <Group>
      <Text ff="monospace">{label}:</Text>
      {children}
      <ActionIcon
        aria-label={`Update ${label}`}
        onClick={onSave}
        disabled={disabled}
        loading={loading}
      >
        <Save size="1rem" />
      </ActionIcon>
    </Group>
  );
}

/** Ends every login session, the one of this tab included. */
function LogOutEverywhere() {
  const { mutate, isPending } = useWrite("EndUserSessions", {
    onSuccess: () => {
      MoghAuth.LOGIN_TOKENS.remove_all();
      clearLocalDrafts();
      location.reload();
    },
  });
  return (
    <Group>
      <ConfirmButton
        icon={<LogOut size="1rem" />}
        variant="filled"
        color="red"
        loading={isPending}
        onClick={() => mutate({})}
      >
        Log Out Everywhere
      </ConfirmButton>
      <Text c="dimmed" size="sm">
        Ends every login session, this one included. Changing the password or
        2FA ends the other sessions.
      </Text>
    </Group>
  );
}
