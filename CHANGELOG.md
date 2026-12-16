# Changelog

The text under each version heading is what the in-app update card shows (up to eight lines), so keep the first lines short and plain.

## 0.10.0

Manage sites and Git deployments together in Websites.

- Preview Git deployments on a test server first. Review the branch and scripts before enabling automatic deploys.
- Connect GitHub, choose a folder inside a repository and follow deployment logs.
- Queue a deploy, pause the schedule or roll back from History.
- Static sites and EdgePane-managed systemd apps can keep separate releases for faster rollback.
- Update existing runners in project Settings to use the new controls.
- Back up databases separately. Rolling back code does not undo migrations.

## 0.9.0

A new machine chooser, and safer changes to your servers.

- Home is now a machine chooser: search, pin, wallpapers, and a Manage view for tags and actions on several servers.
- Search opens the exact site, service, Node app or user, with its config and logs side by side.
- Each server remembers its window layout between sessions.
- Config saves are validated on the server and rolled back if the check or reload fails.
- Backup restores check every file first and extract into a private folder.
- Closing a server or installing an update no longer interrupts unsaved edits or a running backup.
- Paste files copied in Finder to upload them on macOS.

## 0.8.0

Arrange windows your way, and choose what lives in the dock.

- Snap a window to the left or right half by dragging it to a screen edge, or with Ctrl+Alt+Shift and the arrow keys.
- Pin your favourite apps to the dock, or unpin them, from the right-click menu.
- Right-click a dock icon for a new window, pin, or close.
- All Windows previews show snapped and maximized windows correctly.

## 0.7.0

Review AI requests where you work and follow each action in Activity.

- Approve or decline requests in compatible AI clients or from EdgePane. Windows can open the request from a notification.
- Follow approvals, progress and final outcomes in Activity. Job output stays with the AI session that started it.
- Diagnose package problems and approve an APT install with an optional service check in one request.
- See the outcome of package installs and removals in Activity, including failures.
- Open terminals as the selected account and keep shell output separate across connected servers.
- Navigate the refreshed desktop, server switcher and user menu with clearer window titles and keyboard-accessible shortcuts.

## 0.6.0

A new look, and help when package jobs fail.

- Each server gets its own accent colour, shown in the top bar, dock, desktop icons and server cards.
- Refreshed design with better contrast in light and dark mode, and a tidier top bar.
- Failed install and update jobs explain known package problems and offer Fix and retry.
- Repositories checks itself on open, flags broken entries, and lets you edit an entry's text.
- Windows now follow the pointer for focus.

## 0.5.0

A much more capable File Manager.

- Select several files at once, then copy, cut, paste, move, download, or delete them together.
- Paste files copied in Windows Explorer with Ctrl+V to upload them to the current server folder.
- Drag and drop files and folders to upload, with a transfer queue, progress, cancel, and retry.
- Replace, Keep both, or Cancel when a name already exists; interrupted uploads never damage the existing file.
- Search, tabs, bookmarks, and a second pane for moving files between your computer and the server, or between two server folders.
- Preview images and PDFs, and create or extract archives.
- Deleted files go to a recoverable trash.

## 0.4.0

Manage Docker, Kubernetes, and Node apps from EdgePane.

- Docker manages containers, Compose projects, images, volumes, networks, and Swarm.
- Kubernetes shows pods, workloads, services, nodes, events, logs, and resource usage.
- Node (PM2) manages apps across server accounts, with Git redeploys, logs, and crash alerts.
- Websites can deploy a Node repository with PM2 or add a domain to an existing app.
- Fail2ban shows jails and blocked addresses and lets you manage bans.
- Terminal adds copy and paste, a sudo password prompt, and an option to act as another user.
- Backups now support Docker volumes.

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
