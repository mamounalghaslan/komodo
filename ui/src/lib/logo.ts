// Which of the logo's files shows, by the page's own light or dark
// theme (its switch), not the system's.

export type Scheme = "light" | "dark";

const suffix = (scheme: Scheme) => (scheme === "dark" ? "-dark" : "");

/** The still logo, alone or with the name. */
export const logoFile = (scheme: Scheme, name = false) =>
  `/logo${name ? "-with-name" : ""}${suffix(scheme)}.svg`;

/** One run of the animation on the login page. */
export interface AnimationRun {
  scheme: Scheme;
  /** Never the same twice, from `nextRun`. */
  run: number;
}

let lastRun = 0;

/**
 * The number of a new run. It counts from the time, not from 1: the
 * next load of the page, such as after a log out, has to get other
 * numbers than this one (see `animationFile`).
 */
export const nextRun = (now = Date.now()) =>
  (lastRun = Math.max(lastRun + 1, now));

/**
 * The file a run of the animation loads. An SVG plays once from when
 * it is loaded, and the browser keeps it, part-way or at its end, for
 * the next image with the same address, also when the page itself was
 * loaded again in the same tab: only a new address plays it from the
 * start.
 */
export const animationFile = ({ scheme, run }: AnimationRun) =>
  `/logo-animation${suffix(scheme)}.svg?run=${run}`;

/**
 * The run the login page opens with: none where the system asks for
 * less motion, which leaves the still logo until "Play again".
 */
export const firstRun = (
  scheme: Scheme,
  reduceMotion: boolean,
  run: number,
): AnimationRun | undefined => (reduceMotion ? undefined : { scheme, run });

/**
 * The run that shows, or none: the still logo. A run belongs to the
 * theme it was started in. It ends on the still logo, so a change of
 * the theme shows that one and doesn't play again.
 */
export const shownRun = (
  scheme: Scheme,
  played: AnimationRun | undefined,
): AnimationRun | undefined =>
  played?.scheme === scheme ? played : undefined;
