# Changelog

The text under each version heading is what the in-app update card shows (up to eight lines), so keep the first lines short and plain.

## Unreleased

Run Node apps with PM2.

- New Node (PM2) app: finds the apps PM2 already runs, for every account on the server
- Restart, reload, stop, scale and delete apps; read their logs, environment and memory use
- Start an app from a folder, redeploy it from Git, and save the list so a reboot brings it back
- Turn PM2 start at boot on or off, and get an alert when an app crashes for good
- Websites: a Node app type that clones, builds and starts the repository under PM2 behind your domain
- Websites: adding a domain to an app that already runs no longer needs an empty folder

## 0.3.0

Look after your databases, and several servers at once.

- Databases: a Replication tab shows whether a server replicates, its role, health and settings
- Activity view with live progress, a lag chart and a timeline of what changed, plus the server's own log lines
- Start or stop a replica, pause replay, or drop an unused slot (each asks first)
- Scheduled backups of sites and databases, kept on the server with a retention count
- Run a command or package updates on several servers at once, with tags to tell servers apart

Replication works with MySQL, MariaDB and PostgreSQL.

## 0.2.0

Reach more servers, and keep an eye on them.

- Sign in with your SSH agent, or connect through a jump server (bastion)
- Lost connections reconnect by themselves
- New Tunnels app for saved local port forwards
- Import servers from your SSH config, PuTTY, FileZilla or a CSV/JSON file
- Saved passwords can come along into the encrypted vault
- Disk-full forecast, failed sign-in and pending-restart alerts, plus services to keep running
- Snooze alerts, per-server alert rules and quiet hours; history now survives a restart

Imports refuse key files on network shares, and imported names are checked before they are saved.

## 0.1.1

EdgePane now keeps itself up to date.

- New versions are found automatically and download in the background
- Every update is signed and verified before it installs
- Updates install when you quit, or when you choose Restart now
- Settings → Updates shows your version and lets you check by hand
- EdgePane always opens maximized; use the window button to restore it
- The top-bar clock shows the connected server's time; click it to change the server's time zone, switch automatic sync, or set the clock (each change asks first)
- System Monitor shows every CPU core, with a percentage on the active ones

This is the first version that can update itself. If you installed 0.1.0, install this one by hand once.

## 0.1.0

First public preview for Windows.

- Manage Linux servers over SSH: Files, Terminal, Services, Websites, Firewall, Users, Certificates and Database apps
- Host keys are verified and pinned; saved logins are opt-in and stored in an encrypted vault
- Config and file edits are written atomically so a dropped connection cannot corrupt them
- EdgePane now updates itself: new releases download in the background and install when you quit
