// Parsers for text the user types into the UI. Kept free of imports,
// so `node --test src/lib/parse.test.mjs` runs them.

/**
 * Parses a list of `KEY: value` / `KEY=value` pairs, like Core's
 * `parse_key_value_list` does (eg. the termination signal labels).
 * The key ends at the first `=` or `:`, without either at the
 * first space, and the value keeps the rest (spaces, further `:`).
 */
export function parseKeyValue(
  input: string,
): Array<{ key: string; value: string }> {
  const trimmed = input.trim();
  if (trimmed.length === 0) return [];
  return trimmed
    .split("\n")
    .map((line) => line.trim())
    .filter(
      (line) =>
        line.length > 0 && !line.startsWith("#") && !line.startsWith("//"),
    )
    .map((line) => {
      const no_comment = line.split(" #", 1)[0].trim();
      const no_dash = no_comment.startsWith("-")
        ? no_comment.slice(1).trim()
        : no_comment;
      const no_leading_quote = no_dash.startsWith('"')
        ? no_dash.slice(1)
        : no_dash;
      const no_trailing_quote = no_leading_quote.endsWith('"')
        ? no_leading_quote.slice(0, -1)
        : no_leading_quote;
      const separator = no_trailing_quote.search(/[=:]/);
      const at =
        separator === -1 ? no_trailing_quote.indexOf(" ") : separator;
      const [key, value] =
        at === -1
          ? [no_trailing_quote.trim(), ""]
          : [
              no_trailing_quote.slice(0, at).trim(),
              no_trailing_quote.slice(at + 1).trim(),
            ];
      const value_no_leading_quote = value.startsWith('"')
        ? value.slice(1)
        : value;
      const value_no_trailing_quote = value_no_leading_quote.endsWith('"')
        ? value_no_leading_quote.slice(0, -1)
        : value_no_leading_quote;
      return { key, value: value_no_trailing_quote.trim() };
    });
}
