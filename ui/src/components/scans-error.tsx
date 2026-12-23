import { requestErrorMessage } from "@/lib/hooks";
import { Text } from "@mantine/core";

/** Says that what the last disk scans found is missing on the page. */
export default function ScansError({ error }: { error: unknown }) {
  if (!error) return null;
  return (
    <Text c="red" size="sm" role="alert">
      The last scans couldn't be loaded: {requestErrorMessage(error)}
    </Text>
  );
}
