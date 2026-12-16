---
title: "How to manage a Linux server without living in the terminal"
description: "Connect over SSH, check the host key, and handle files, logs, services and sites from a desktop window. Here is the first hour with a new server."
publishedAt: "2026-12-16"
category: "Guide"
featured: true
---

You have just been handed a Linux server. Maybe it is a fresh VPS, maybe it is the box that has run a client's site since 2019. Either way the first question is the same: where do I click?

A terminal answers that question with a blinking cursor. That is fine if you remember the commands. Most of us remember about half of them and search for the rest. This guide walks through the first hour with a server using a desktop app instead, and where the terminal still earns its place.

## What you need

A computer running Windows, macOS or Linux, and a server you can reach over SSH. That means a host name or IP address, a user, and a password, an SSH key or a running SSH agent. EdgePane manages Linux servers that use `systemd`. The tested paths are Ubuntu and Debian, and the Fedora and RHEL family.

Nothing has to be installed on the server. EdgePane connects over SSH and runs ordinary commands, so there is no agent and no control panel to set up first.

## Add the server and check its fingerprint

Add a server with its host, port, user and login. If you already have servers in `~/.ssh/config`, PuTTY or FileZilla, use **Import servers** and skip the typing. A server that sits behind a bastion can be reached through another saved server.

The first connection shows the server's host-key fingerprint. Do not click through it. Compare it with the fingerprint in your hosting provider's console, or read it on the server:

```
ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub
```

If the two match, choose **Trust and connect**. The key is pinned from then on, and a changed key is refused. That one comparison is what protects you from connecting to the wrong machine.

## Look before you touch

Start with the apps that cannot change anything.

- **Overview** and **System Monitor** show CPU, memory, load, network and storage. System Monitor adds per-core CPU and a live process list.
- **Logs** reads the server's log files and service journals, so a failing site is a click away instead of a `journalctl` flag you have to recall.
- **Security** shows what is exposed and who has signed in.

Five minutes here usually tells you whether the server is healthy, and which of its services matter.

## Make a change

Say the site needs a new setting. Open **Files** or **Server Settings** and edit the file in the editor. Three things happen that a bare terminal does not do for you:

1. The change is validated on the server before it is applied, and rolled back if the check or the reload fails.
2. The file is written atomically, so a dropped connection cannot leave a half-written config behind.
3. The previous version is kept. If the new one is wrong, restore the old one. The current version is saved first, so even a restore can be undone.

Files also behaves like a file manager. Select several items with Ctrl-click or Shift-click, copy and paste between folders, drag files in to upload them, and open **Transfers** to watch progress. On Windows, copy files in File Explorer and press Ctrl+V in a server folder to upload them.

## Services, sites and the rest

Once files and logs feel familiar, the other apps follow the same pattern: **Services** starts, stops and restarts units, **Websites** shows each site with its domains, HTTPS and deploys, **Firewall** manages rules with lockout protection, and **Backups** schedules backups of sites and databases. Databases, Docker, Kubernetes and Node apps have their own windows.

If you manage more than one server, Home lets you tag them and run actions on several at once.

## Where the terminal still wins

EdgePane includes a **Terminal** app for exactly this reason. Some jobs are quicker typed: a one-off `grep` across logs, a script you already have, a package that needs a flag nobody put in a menu. The aim is not to ban the shell. It is to make the shell the exception instead of the only way in.

## A caution

EdgePane is a public preview. Try it on a non-production server first, keep your own backups, and learn what each app does before you point it at something that matters.

[↗](https://github.com/ritechoice23/edgepane/blob/main/docs/getting-started.md) **EdgePane getting started guide** has the full list of supported systems and file features.
