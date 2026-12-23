// Paths of the webhook listener urls Core serves (bin/core/src/api/
// listener/router.rs): `/<resource>/<id or name>/<...>`. Every segment
// is percent-encoded: a name with `/`, `#` or `?` would otherwise add a segment or cut the url, so no route
// matched and every push was refused. Core's router (axum) decodes the
// segments back.
//
// No `@/` imports: `node --test src/lib/webhook.test.mjs` loads this
// file directly.

export type WebhookResource = "build" | "repo" | "stack";

/** The resource is named in the url by its id or by its name. */
export type WebhookIdOrName = "Id" | "Name";

export function webhookPath(
  resource: WebhookResource,
  target: { idOrName: WebhookIdOrName; id: string; name: string | undefined },
  ...rest: string[]
) {
  const idOrName =
    target.idOrName === "Id" ? target.id : (target.name ?? "...");
  return "/" + [resource, idOrName, ...rest].map(encodeURIComponent).join("/");
}
