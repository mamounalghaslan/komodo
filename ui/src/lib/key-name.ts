import { credentialNameError } from "mogh_ui";

/**
 * The name rule of api keys and signing keys, for the create dialogs
 * and the renames alike (the create dialogs had none: Core refused a
 * name over the limit after it was sent). Komodo's keys may go unnamed
 * (Core takes an empty name), so that is fine here too.
 */
export const keyNameError = (name: string) =>
  credentialNameError(name, { required: false });
