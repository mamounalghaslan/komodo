import { Box, type BoxProps, useComputedColorScheme } from "@mantine/core";
import { logoFile } from "@/lib/logo";

/** Read at once: otherwise a dark page loads the light file first. */
const AT_ONCE = { getInitialValueInEffect: false };

export const useScheme = () => useComputedColorScheme("light", AT_ONCE);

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
