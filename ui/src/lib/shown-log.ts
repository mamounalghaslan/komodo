export type LogStream = "stdout" | "stderr";

/** What the log section shows of a log or a search of one. */
export interface ShownLog {
  stream: LogStream;
  /** Whether there is another stream to look at. */
  canSwitch: boolean;
  text: string | undefined;
  /** What to show in place of an empty text. */
  empty: string;
  /** What there is to say about it, above the text. */
  note?: { text: string; failed: boolean };
}

/**
 * Of a log, the stream which is asked for, or the only one which has
 * something. A search puts all lines it finds into stdout. Its stderr is
 * about the search: that a term was searched for as plain text, or why it
 * ended before the log did. Without it, no lines would read as "not in the
 * log". A log which failed part way has the reason as the last line of its
 * stderr, which is shown with stdout too.
 */
export function shownLog(
  log: { stdout: string; stderr: string; success: boolean } | undefined,
  wanted: LogStream,
  searching: boolean,
  /** Why there is no log, if the request failed. */
  error?: string,
): ShownLog {
  if (searching) {
    const text = error ?? log?.stderr.trim();
    return {
      stream: "stdout",
      canSwitch: false,
      text: log?.stdout,
      // Only a search which went through the whole log tells.
      empty: log?.success ? "No lines match" : "",
      note: text
        ? { text, failed: error !== undefined || !log?.success }
        : undefined,
    };
  }
  const canSwitch = !!log?.stdout && !!log.stderr;
  const only = log?.stdout ? "stdout" : log?.stderr ? "stderr" : wanted;
  const stream = canSwitch ? wanted : only;
  const reason =
    error ??
    (log && !log.success && stream === "stdout"
      ? log.stderr.trim().split("\n").at(-1)
      : undefined);
  return {
    stream,
    canSwitch,
    text: log?.[stream],
    empty: "No log.",
    note: reason ? { text: reason, failed: true } : undefined,
  };
}
