// How a new server's agent gets the settings it needs to connect, for
// each way of installing it. docsite/docs/connect-servers.md and
// scripts/readme.md show the same: change them together.
//
// No `@/` imports: `node --test src/lib/agent-settings.test.mjs` loads
// this file directly.

export interface NewAgent {
  /** How the server reaches Komodo. */
  coreAddress: string;
  /** What the server is called. */
  name: string;
  onboardingKey: string;
}

/** Without a character that means something to a shell or to Compose. */
const PLAIN = /^[\w@%+=:,./-]+$/;

/**
 * `value` as it is when it is plain, else in single quotes, with
 * `quote` in place of a single quote in it.
 */
const quoted = (value: string, quote: string) =>
  PLAIN.test(value) ? value : `'${value.replaceAll("'", quote)}'`;

/**
 * Runs scripts/setup-periphery.py. It asks for the key, which would
 * stay in the shell's history otherwise, and show in the list of
 * processes. One command for the shell, as `read` would take the next
 * line of a pasted text for the key.
 */
export function agentInstallCommand({
  coreAddress,
  name,
}: Pick<NewAgent, "coreAddress" | "name">): string {
  const word = (value: string) => quoted(value, "'\\''");
  return [
    `read -rsp "Onboarding key: " PERIPHERY_ONBOARDING_KEY &&`,
    `export PERIPHERY_ONBOARDING_KEY &&`,
    `python3 setup-periphery.py --binary periphery \\`,
    `  --core-address ${word(coreAddress)} --connect-as ${word(name)} &&`,
    `systemctl enable periphery; unset PERIPHERY_ONBOARDING_KEY`,
  ].join("\n");
}

/** The lines for `periphery.env`, for an agent in a container. */
export function agentEnvLines({
  coreAddress,
  name,
  onboardingKey,
}: NewAgent): string {
  const value = (value: string) => quoted(value, "\\'");
  return [
    `PERIPHERY_CORE_ADDRESS=${value(coreAddress)}`,
    `PERIPHERY_CONNECT_AS=${value(name)}`,
    `PERIPHERY_ONBOARDING_KEY=${value(onboardingKey)}`,
  ].join("\n");
}

/**
 * The lines for the `periphery.config.toml` of an agent that is
 * installed already. They take the place of those the installer wrote,
 * so they have the same names. JSON writes a string as TOML does, with
 * the same escapes.
 */
export function agentConfigLines({
  coreAddress,
  name,
  onboardingKey,
}: NewAgent): string {
  return [
    `core_address = ${JSON.stringify(coreAddress)}`,
    `connect_as = ${JSON.stringify(name)}`,
    `onboarding_key = ${JSON.stringify(onboardingKey)}`,
  ].join("\n");
}
