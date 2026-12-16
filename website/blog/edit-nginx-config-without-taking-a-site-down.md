---
title: "How to edit nginx config without taking a site down"
description: "A typo in a server block can stop every site on the machine. Validate first, keep the old version, and know how to go back."
publishedAt: "2026-12-16"
category: "Guide"
---

The change looks small. You add a redirect, save the file and restart nginx. It does not come back, and neither do the other five sites on the same server, because they share one nginx process and one broken file stops all of them from starting.

Config edits do not have to be a gamble. The habit is the same whether you type it or use a tool: check the file before you apply it, and keep a way back.

## Check before you reload

nginx can test a configuration without applying it. On the server, run:

```
sudo nginx -t
```

It parses every included file and reports the first error with a file name and line number. Nothing is applied until you reload afterwards. A reload with a bad file is refused and nginx keeps running the old configuration, but a restart with a bad file leaves nginx stopped, and with it every site it serves. Testing first removes the risk.

[↗](https://nginx.org/en/docs/beginners_guide.html) **nginx beginner's guide** covers the commands and the structure of the config.

## Keep the old file

Before editing, copy the file so you can undo the change:

```
sudo cp /etc/nginx/sites-available/shop.conf /etc/nginx/sites-available/shop.conf.bak
```

That works, until you forget, or edit three files and cannot remember which backup belongs to which change. A tool can do this for you every time.

## Make the same edit in EdgePane

Open the site in **Websites**, or open the file in **Files** or **Server Settings**, and edit it in the editor. When you save:

- The config is **validated on the server**. If the check or the reload fails, the change is rolled back instead of left half-applied.
- The file is **written atomically**. A lost connection mid-save cannot leave a truncated config.
- The **previous version is kept**, 30 per file by default, adjustable in Preferences.

If a site misbehaves after a change that passed validation, because a redirect loops for example, open the file's previous versions and restore the earlier one. Restoring saves the current version first, so you can switch back if the restore was the wrong call.

## Read the logs, then change one thing

Open the site's **Logs** next to the config. Make one change at a time, reload, and watch the access and error logs for a minute. A single change that breaks something is easy to find. Five changes at once are not.

## What validation does not catch

A config can be perfectly valid and still wrong. It can point at a port nothing listens on, send traffic to the wrong site, or redirect in a loop. Validation tells you nginx can parse the file. It does not tell you the site works. After every change, load the page and check the log.

Firewall rules and certificates are separate. If a change touches port 80 or 443, check that the firewall allows them and that the certificate matches the domain.

## A short checklist

1. Copy or snapshot the file first.
2. Change one thing.
3. Validate, then reload.
4. Load the site and read the error log.
5. If it is wrong, restore the previous version and start again.

Done by hand, this takes discipline. Done in a tool that does steps 1 to 3 for you, it takes a minute.
