// How long a new credential (an onboarding key) stays valid.
//
// No `@/` imports: `node --test src/lib/expiry.test.mjs` loads this
// file directly.

const ONE_DAY_MS = 24 * 60 * 60 * 1000;

/** The `expires` of a create request, in unix ms. */
export function expiresAt(days: number, now = Date.now()) {
  return now + days * ONE_DAY_MS;
}
