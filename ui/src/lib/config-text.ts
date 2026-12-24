// The settings of a config as names and values, for the changes in its
// Save dialog, which are given as JSON.
//
// No `@/` imports: `node --test src/lib/config-text.test.mjs` loads
// this file directly.

/** `duration_minutes`: "Duration minutes". */
export function fieldName(field: string) {
  const words = field
    .replace(/_/g, " ")
    .replace(/\b(cpu|gpu|tls|ip|gb)\b/g, (word) => word.toUpperCase());
  return words.charAt(0).toUpperCase() + words.slice(1);
}

function isObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isEmpty(value: unknown) {
  return (
    value === "" ||
    value === null ||
    value === undefined ||
    (Array.isArray(value) && value.length === 0)
  );
}

/** The lines of a value: one for a plain one, more for a list or object. */
function lines(value: unknown): string[] {
  if (Array.isArray(value)) {
    // A blank line between entries of several lines each.
    return value.flatMap((entry, i) => [
      ...(i > 0 && isObject(entry) ? [""] : []),
      ...lines(entry),
    ]);
  }
  if (isObject(value)) {
    // A choice with its settings, eg. a disk rule: the choice first.
    if (typeof value.type === "string" && isObject(value.params)) {
      return [value.type, ...lines(value.params)];
    }
    return Object.entries(value)
      .filter(([, value]) => !isEmpty(value))
      .flatMap(([field, value]) => {
        const text = lines(value);
        return text.length === 1 && !Array.isArray(value)
          ? [`${fieldName(field)}: ${text[0]}`]
          : [`${fieldName(field)}:`, ...text.map((line) => `  ${line}`)];
      });
  }
  if (typeof value === "boolean") return [value ? "Yes" : "No"];
  return String(value).split("\n");
}

/**
 * A changed value to read. JSON is told by its brackets: every other
 * text (a script, a url) stays as it is.
 */
export function configText(text: string) {
  if (!/^\s*[[{]/.test(text)) return text;
  try {
    const value: unknown = JSON.parse(text);
    return isEmpty(value) ? "None" : lines(value).join("\n");
  } catch {
    return text;
  }
}
