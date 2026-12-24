---
title: What this is
slug: /
description: One page for every GPU server, and a way to free the disk space Docker wastes.
---

Tegu shows one administrator a whole fleet of servers at once: how busy they are, which disks are
filling up, and what Docker keeps on them that nobody uses. It can delete that waste, after you
have looked at it and clicked.

![The dashboard: processor, memory, disk and GPU use of each server](../static/img/dashboard-light.webp#gh-light-mode-only)
![The dashboard: processor, memory, disk and GPU use of each server](../static/img/dashboard-dark.webp#gh-dark-mode-only)

## What it does

- Shows processor, memory, disk, network and NVIDIA GPU use of every server, now and over time.
- Lists the containers, images and volumes of every server in one place, with each container's log.
- Finds stopped containers, unused images, unattached volumes and build cache, and deletes the ones you choose.
- Sends an alert when a disk fills up, a server is offline, or a backup fails.
- Gives the servers new keys and backs up its own database every day.

## What it doesn't do

It never starts, stops, builds or deploys anything, and it can't open a terminal or run a command on a server.
It deletes nothing on a server by itself. Of its own data, it deletes old statistics, alerts and backups, after the time
you [set](configuration.md#history).

## The parts

| Part | Where it runs | What it does |
|---|---|---|
| **Core** | one machine, in a container | the web page, the history, the alerts |
| **MongoDB** | beside Core, in a container | stores everything |
| **The agent** | every server | reads the statistics, asks Docker, deletes what you chose |

The agent's program, service, files and settings are called `periphery`. It usually connects to Core, so
the servers need no open port. Core and each agent prove who they are with a key.

Start with [Install](install.md), or with [Upgrade from Komodo 2.4](upgrade-from-2.4.md) if you have Komodo running already.

## Where it comes from

Tegu is a fork of [Komodo](https://github.com/moghtech/komodo) by Mogh Technologies, which builds and deploys software on many servers. A tegu is a lizard
too, smaller than a Komodo dragon, as this is a smaller Komodo. The G stands for GPUs. Both programs are under the GPL-3.0 licence.
