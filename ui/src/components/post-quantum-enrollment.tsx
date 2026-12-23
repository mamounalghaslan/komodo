import { Group } from "@mantine/core";
import { CopyButton, PostQuantumStatus } from "mogh_ui";
import { postQuantumLabel } from "@/lib/post-quantum";

/** Whether a key is enrolled with its post-quantum key: mogh_ui's
 * `PostQuantumStatus` badge with a label that says for what, and for
 * an enrolled key a button which copies the fingerprint of its
 * post-quantum key. */
export function PostQuantumEnrollment({
  fingerprint,
}: {
  fingerprint: string | null | undefined;
}) {
  return (
    <Group gap="xs" wrap="nowrap">
      <PostQuantumStatus fingerprint={fingerprint}>
        {postQuantumLabel(fingerprint)}
      </PostQuantumStatus>
      {fingerprint ? (
        <CopyButton
          content={fingerprint}
          label="post-quantum fingerprint"
          buttonSize="sm"
          size="0.9rem"
        />
      ) : null}
    </Group>
  );
}
