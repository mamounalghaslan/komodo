// Paths of the pages named by a container, image or volume name.
// Names go into the path percent-encoded: one holding `/`, `?` or `#`
// would otherwise match no route, or another page's. React Router
// decodes the params, the pages read the names as they are.
//
// No `@/` imports: `node --test src/lib/links.test.mjs` loads this
// file directly.

const segment = encodeURIComponent;

export function containerLink(serverId: string, container: string) {
  return `/servers/${segment(serverId)}/container/${segment(container)}`;
}

export function imageLink(serverId: string, image: string) {
  return `/servers/${segment(serverId)}/image/${segment(image)}`;
}

export function volumeLink(serverId: string, volume: string) {
  return `/servers/${segment(serverId)}/volume/${segment(volume)}`;
}

/** The cleanup of one server. */
export function cleanupLink(server: string) {
  return `/cleanup?server=${segment(server)}`;
}
