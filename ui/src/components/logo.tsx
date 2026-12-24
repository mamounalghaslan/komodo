import {
  ActionIcon,
  Box,
  type BoxProps,
  Tooltip,
  useComputedColorScheme,
} from "@mantine/core";
import { useReducedMotion } from "@mantine/hooks";
import { RotateCcw } from "lucide-react";
import { useState } from "react";
import {
  type AnimationRun,
  animationFile,
  firstRun,
  logoFile,
  shownRun,
} from "@/lib/logo";
import classes from "./logo.module.scss";

/** Read at once: otherwise a dark page loads the light file first. */
const AT_ONCE = { getInitialValueInEffect: false };

const useScheme = () => useComputedColorScheme("light", AT_ONCE);

/** The logo, in the colors of the page's theme. */
export function Logo({ name, ...props }: { name?: boolean } & BoxProps) {
  return (
    <Box
      component="img"
      src={logoFile(useScheme(), name)}
      alt="Tegu"
      {...props}
    />
  );
}

/** Counts the runs, also over several visits to the login page. */
let runs = 0;

/**
 * The lizard walks in and curls into the logo: once, and again with the
 * button. Its space is there from the start.
 */
export function LogoAnimation() {
  const scheme = useScheme();
  const reduceMotion = useReducedMotion(false, AT_ONCE);
  const [played, setPlayed] = useState<AnimationRun | undefined>(() =>
    firstRun(scheme, reduceMotion, ++runs),
  );
  const run = shownRun(scheme, played);
  return (
    <div className={classes.stage}>
      {run ? (
        <img
          src={animationFile(run)}
          alt="Tegu"
          className={classes.animation}
        />
      ) : (
        <Logo name className={classes.still} />
      )}
      <Tooltip label="Play again">
        <ActionIcon
          className={classes.again}
          variant="default"
          // Round: the theme sets its own `radius`.
          bdrs="xl"
          size="md"
          aria-label="Play again"
          onClick={() => setPlayed({ scheme, run: ++runs })}
        >
          <RotateCcw size="0.95rem" />
        </ActionIcon>
      </Tooltip>
    </div>
  );
}
