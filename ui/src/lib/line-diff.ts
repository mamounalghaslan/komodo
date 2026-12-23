// Which lines of a changed text differ, for the Before / After blocks
// (components/plain-text.tsx).
//
// No `@/` imports: `node --test src/lib/line-diff.test.mjs` loads this
// file directly.

/** The most line pairs compared: about 25 MB and a fraction of a second. */
const MAX_CELLS = 12_500_000;

export interface LineDiff {
  /** By line of `original`: it isn't kept. */
  removed: boolean[];
  /** By line of `modified`: it is new. */
  added: boolean[];
  /** Too much changed to compare: all of that stretch is marked. */
  tooLarge: boolean;
}

/**
 * The lines of each text which are not part of their longest common
 * sequence of lines: a moved line is removed in one place and added in
 * the other, and a repeated line counts as often as it occurs.
 */
export function diffLines(original: string[], modified: string[]): LineDiff {
  const removed = original.map(() => false);
  const added = modified.map(() => false);

  // What starts and ends both is kept, so a small change in a long
  // text compares only the lines around it.
  let start = 0;
  let aEnd = original.length;
  let bEnd = modified.length;
  while (start < aEnd && start < bEnd && original[start] === modified[start]) {
    start++;
  }
  while (
    aEnd > start &&
    bEnd > start &&
    original[aEnd - 1] === modified[bEnd - 1]
  ) {
    aEnd--;
    bEnd--;
  }

  const n = aEnd - start;
  const m = bEnd - start;
  // Too much changed to compare: the whole stretch counts as changed.
  if (n * m > MAX_CELLS) {
    removed.fill(true, start, aEnd);
    added.fill(true, start, bEnd);
    return { removed, added, tooLarge: true };
  }

  // common[i * width + j]: the length of the longest common sequence of
  // the lines from i and from j on. It fits 16 bits: n * m is capped, so
  // the shorter side has under 3,600 lines.
  const width = m + 1;
  const common = new Uint16Array((n + 1) * width);
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      common[i * width + j] =
        original[start + i] === modified[start + j]
          ? common[(i + 1) * width + j + 1] + 1
          : Math.max(common[(i + 1) * width + j], common[i * width + j + 1]);
    }
  }

  let i = 0;
  let j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && original[start + i] === modified[start + j]) {
      i++;
      j++;
    } else if (
      j === m ||
      (i < n && common[(i + 1) * width + j] >= common[i * width + j + 1])
    ) {
      removed[start + i++] = true;
    } else {
      added[start + j++] = true;
    }
  }
  return { removed, added, tooLarge: false };
}

/** An empty text has no line, rather than an empty one. */
const linesOf = (text: string) => (text ? text.split("\n") : []);
const withoutCr = (line: string) => line.replace(/\r$/, "");

/**
 * Both texts in runs of changed and kept lines, and what the marks don't
 * tell. A line which only ends in another way (CRLF) counts as kept: it
 * looks the same.
 */
export function diffTexts(original: string, modified: string) {
  const a = linesOf(original);
  const b = linesOf(modified);
  const before = a.map(withoutCr);
  const after = b.map(withoutCr);
  const { removed, added, tooLarge } = diffLines(before, after);
  // The kept lines of both are the same ones, in the same order.
  const keptAfter = b.filter((_, i) => !added[i]);
  const endings = a
    .filter((_, i) => !removed[i])
    .some((line, i) => line !== keptAfter[i]);
  return {
    before: lineRuns(before, removed),
    after: lineRuns(after, added),
    notes: [
      tooLarge &&
        "Too much changed to compare it line by line: everything from the first to the last change is marked.",
      endings &&
        "Lines which aren't marked differ in their line endings (CRLF or LF).",
    ].filter((note) => note !== false),
  };
}

/** Neighboring lines which are all changed, or all not. */
export function lineRuns(lines: string[], changed: boolean[]) {
  const runs: { changed: boolean; lines: string[] }[] = [];
  lines.forEach((line, i) => {
    const last = runs.at(-1);
    if (last && last.changed === changed[i]) {
      last.lines.push(line);
    } else {
      runs.push({ changed: changed[i], lines: [line] });
    }
  });
  return runs;
}

/**
 * A list written as one line of JSON, as the Save dialog is given one,
 * with an entry per line, so that the changed entry can be told apart.
 */
export function listPerLine(text: string) {
  if (!text.startsWith("[") || text.includes("\n")) return text;
  try {
    return JSON.stringify(JSON.parse(text), null, 2);
  } catch {
    return text;
  }
}
