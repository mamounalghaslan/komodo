---
title: Dashboard
description: What the first page and the server pages show.
---

The first page shows all servers: totals at the top, one row per server, and charts over time below.

## The table

| Column | What it shows |
|---|---|
| Name | red, with "Offline", when Core can't reach the server. Gray, with "Disabled", when **Monitored** is switched off in **Settings > Servers** |
| CPU | use now. Yellow from 90%, red from 99% |
| Memory | use now. Yellow from 75%, red from 95% |
| Disk | every disk the agent reports, in the color of that server's [alert limits](alerts.md) |
| Cleanup | what the last [disk scan](cleanup.md) found. Click it to see the items |
| GPU | the load of each NVIDIA GPU |
| Load Avg, Net | the load average and the network traffic |

You can filter by server, search, and sort by any of these uses. The browser remembers it.

An offline server shows no numbers. After 3 minutes, [an alert](alerts.md#server-offline) is sent.

## The charts

Charts cover the servers shown in the table, up to eight that are online. To compare others, filter for them. The menu above the
charts sets how far apart the points are, from 5 seconds to a day. Points closer together than Core asks the servers
([every 15 seconds](configuration.md#history)) aren't there. Core keeps the last 14 days.

## A server's page

Click a server's name.

- **Stats**: the server's own charts, disks, GPUs, processes and containers.
- **Docker**: its containers, images, volumes and networks.
- **Config**: its address and key, disks to ignore, its alerts and maintenance windows.

A disk you don't care about, such as a mounted ISO file, can be left out with **Ignore Disks** in **Config**.

## Containers, Images, Volumes

These pages list what Docker has on all servers, with the Compose project it belongs to. A container's page has its log, which you can search
with a [regular expression](https://docs.rs/regex/latest/regex/#syntax), and Docker's full description of it under **Inspect**. Stopped containers can be [deleted](cleanup.md#delete)
here, after typing "delete".

An image's size here includes the layers it shares with others, so the sizes add up to more than the disk holds.
A volume's size comes from the last disk scan, as Docker only measures volumes then.
