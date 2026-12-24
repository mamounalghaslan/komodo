---
title: Cleanup
description: Find what Docker keeps that nothing uses, and delete it.
---

Docker keeps stopped containers, old images, volumes and build cache until somebody deletes them. This page finds them on
every server, and deletes the ones you choose.

![The cleanup page: what each server can free, and the items found](../static/img/cleanup-light.webp#gh-light-mode-only)
![The cleanup page: what each server can free, and the items found](../static/img/cleanup-dark.webp#gh-dark-mode-only)

## Scan

Click **Scan now**. Nothing scans by itself. To scan one server only, click it in the table first.

Docker has to measure every volume, which can take minutes on a large disk. A scan is given up after 30 minutes. Servers are scanned
at the same time, so a slow one doesn't hold up the others. If a scan fails, the page keeps the numbers of the last good one and
says so. **Previous scans** shows how the waste grew over time. A server that a scan left out counts as its last scan found it: cleanups since then aren't taken off.

## What counts as waste

| Kind | What it is |
|---|---|
| Stopped containers | exited, dead, or created more than an hour ago and never started |
| Unused images | no running or paused container uses them. The Images page marks something else: images without any container, not even a stopped one |
| Unattached volumes | no container refers to them, not even a stopped one |
| Build and CI cache | Docker's build cache that isn't in use, and the cache volumes GitLab Runner makes |

An image's size here is what deleting it frees, without the layers it shares with other images.
Docker doesn't record when a volume was last used, so it says "Unknown". For an image, the time comes from the containers made from it.

**Docker disk** shows how full the disk with Docker's data is, and how full it would be after deleting everything found.

## Delete

Select items and click **Delete selected**. You see what goes and how much space that frees before anything happens.
For images it says "up to": layers that Docker's build cache also uses are only freed when you delete the build cache too.
The items of an offline server can't be selected.

The column **If deleted** says what you lose:

| Text | Meaning |
|---|---|
| Safe, gets rebuilt | cache, also the downloads that builds keep in cache mounts (`RUN --mount=type=cache`). The next build takes longer |
| Loses its logs and files | a stopped container. Files saved inside it are lost for good. Its volumes stay, and show up in the next scan |
| Was pulled from docker.io | Docker says the image was downloaded from there. Komodo doesn't check that it still can be |
| Built here, may be the only copy | nobody may be able to get this image back |
| Origin unknown, may be the only copy | Docker doesn't say where the image came from. Older Docker versions and Podman never do |
| May hold data | a volume. Ask the team first |

For volumes, stopped containers, and images that may be the only copy, you have to type "delete".

Some rows stand for several items:

- The stopped containers of one Compose project are one row.
- An image that stopped containers still refer to selects those containers too, as Docker keeps it until they are gone.

## What protects what is in use

The agent looks at each item again right before deleting it, and leaves it alone if anything changed since the scan: a container
that was started again, an image a container uses now, one that got a new tag or was pulled by its digest, a volume that was created
anew under the same name.
It never uses Docker's force option.

Docker's build cache is one item, and Docker can't be told to delete only what the scan saw of it. So everything goes that no build
is using at that moment, also what was added since the scan.

Each server's cleanup is one entry in **Updates**. It lists every item with its result, and the free space before and after. The entry counts as
failed when anything wasn't deleted, so have a look: "kept, it was started again" is a good failure.

There is no automatic cleanup, and no undo.

## "Update this server's agent"

Agents from version 2.4 can't scan or clean up. [Update the agent](connect-servers.md#update-an-agent).
