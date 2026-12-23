// The label of a key's post-quantum enrollment. What the UI otherwise
// knows about signing keys is mogh_ui's `signing-key.ts`.
//
// No `@/` or package imports: `node --test src/lib/signing-key.test.mjs`
// loads this file directly.

export const ENROLLED_LABEL = "Post-quantum enrolled";

/** The text of mogh_ui's `PostQuantumStatus` where no header says what
 * the key is enrolled for (the Periphery Public Key of a Server). */
export function postQuantumLabel(
  fingerprint: string | null | undefined,
): string {
  return fingerprint ? ENROLLED_LABEL : "Not post-quantum enrolled";
}
