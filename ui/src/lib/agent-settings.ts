// The settings a new server's agent needs to connect.
//
// No `@/` imports: `node --test src/lib/agent-settings.test.mjs` loads
// this file directly.

/**
 * The lines for the agent's `periphery.config.toml`. JSON writes a
 * string as TOML does, with the same escapes.
 */
export function agentSettings({
  coreAddress,
  name,
  onboardingKey,
}: {
  /** How the server reaches Komodo. */
  coreAddress: string;
  /** What the server is called. */
  name: string;
  onboardingKey: string;
}): string {
  return [
    `core_addresses = [${JSON.stringify(coreAddress)}]`,
    `connect_as = ${JSON.stringify(name)}`,
    `onboarding_key = ${JSON.stringify(onboardingKey)}`,
  ].join("\n");
}
