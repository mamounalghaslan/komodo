// Which of the logo's files shows, by the page's own light or dark
// theme (its switch), not the system's.

export type Scheme = "light" | "dark";

const suffix = (scheme: Scheme) => (scheme === "dark" ? "-dark" : "");

/** The still logo, alone or with the name. */
export const logoFile = (scheme: Scheme, name = false) =>
  `/logo${name ? "-with-name" : ""}${suffix(scheme)}.svg`;
