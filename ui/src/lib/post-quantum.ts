// The label of a key's post-quantum enrollment.
//
// No `@/` or package imports: `node --test src/lib/post-quantum.test.mjs`
// loads this file directly.

export const ENROLLED_LABEL = "Post-quantum enrolled";

/** The text of mogh_ui's `PostQuantumStatus` where no header says what
 * the key is enrolled for (the Periphery Public Key of a Server). */
export function postQuantumLabel(
  fingerprint: string | null | undefined,
): string {
  return fingerprint ? ENROLLED_LABEL : "Not post-quantum enrolled";
}
