# Tegu, a small fleet monitor

One page for one administrator who looks after many GPU servers that many teams share. It shows how busy every server is, which disks are filling up,
and what Docker keeps on them that nobody uses, and it deletes that waste when you say so.

Tegu is a fork of [Komodo](https://github.com/moghtech/komodo). The original builds and deploys software on many servers. This fork keeps its monitoring
and removes the rest. A tegu is a lizard too, smaller than a Komodo dragon, as this is a smaller Komodo. The G stands for GPUs.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docsite/static/img/dashboard-dark.webp">
  <img alt="The dashboard: processor, memory, disk and GPU use of each server" src="docsite/static/img/dashboard-light.webp">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docsite/static/img/cleanup-dark.webp">
  <img alt="The cleanup page: what each server can free, and the items found" src="docsite/static/img/cleanup-light.webp">
</picture>

## What it does

- Shows processor, memory, disk, network and NVIDIA GPU use of all servers, now and over time.
- Lists the containers, images and volumes of all servers in one place, with each container's log.
- Finds stopped containers, unused images, unattached volumes and build cache, and deletes the ones you choose.
- Sends an alert to Slack, Discord, ntfy, Pushover or any web address when a disk fills up, a server is offline,
  or a backup fails.
- Gives the servers new keys and backs up its own database every day.

## What it leaves out

It doesn't build, deploy, start or stop anything, has no terminals, and has one account. Nothing on a server is deleted without a click.
If you need those, use the original.

## Build and install

Nothing is published to download. This builds everything, with only podman or docker:

```sh
scripts/build-release.sh
```

It writes the images of Core and the agent, and the agent as a program for systemd, to `release/3.0.0`. Then follow:

1. [Install](docsite/docs/install.md)
2. [Connect servers](docsite/docs/connect-servers.md)

If you have Komodo 2.4 running, read [Upgrade from Komodo 2.4](docsite/docs/upgrade-from-2.4.md) instead. Your settings and history stay, and you can go back.

## Read more

The documentation is in [`docsite/docs`](docsite/docs). To read it as a site, run `npm ci && npm start` in `docsite`. To work on the code, see
[Development](docsite/docs/development.md).

## Credit and licence

Komodo was made by [Mogh Technologies](https://github.com/moghtech) and its contributors. This fork isn't connected to them: please don't ask them about it.

Licensed under the [GPL-3.0](LICENSE), like the original, and without any warranty.
The font and icons in [`ui/public/fonts`](ui/public/fonts) have their own licences, next to them there.
