# Getting started

## Where it runs

| | Supported |
|---|---|
| **Computer running EdgePane** | Windows 10/11 x64 is the tested target. Preview installers are available for macOS (Apple silicon and Intel) and Linux x64. |
| **Servers it manages** | Linux over SSH with `systemd` and GNU userland. Tested paths: Ubuntu/Debian (`apt`, UFW) and Fedora/RHEL family (`dnf`, firewalld). |

## First connection

1. Download and install EdgePane for your platform from [↗](https://github.com/ritechoice23/edgepane/releases/latest) **GitHub Releases**.
2. **Add a server:** host, port, user, and a password, SSH key or your SSH agent.
   - A server behind a bastion can be reached "through" another saved server.
   - `Import servers` finds the hosts in your `~/.ssh/config`, PuTTY and FileZilla, or reads a CSV/JSON file. Saved passwords can come too, into the encrypted vault.
3. **Verify the fingerprint.** The first time you connect, EdgePane shows the server's host-key fingerprint. Compare it with the fingerprint your hosting provider's console shows for the server, or read it on the server with `ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub`, before choosing *Trust and connect*. It is pinned from then on, and a changed key is refused.
4. **Open an app:** tail logs in **Logs**, edit a config in **Files** or **Server Settings** (validated before it is applied), manage the **Firewall**.

Administrative changes may require root or sudo. Files follows the permissions of the connected account or the selected **Run as** user.

## Apps

Files, Logs, Terminal, Services, Software store, Websites, Server Settings, Scheduled Tasks, Software Update, Firewall, Users & Groups, Certificates, Database, Docker, Node apps (PM2), Backups, Tunnels and System Monitor. From Home you can tag servers and run actions on several at once. [Node apps](node-apps.md) explains the PM2 app.

## Working with files

- Use Ctrl-click or Shift-click to select multiple items. Copy or cut them and paste into another folder, tab, or remote pane.
- On Windows, copy files or folders in File Explorer, then press Ctrl+V in the target server folder in Files to upload them.
- Drop files or folders into the remote list to upload. Open **Transfers** to see progress, cancel queued work, or retry an item. Use **Local + remote** to browse a local destination alongside the server.
- Use **Search subfolders** to find a name below the current folder. Click a match to reveal it. Bookmarks and the last visited folder are saved per server.
- Open **Trash in this folder** to restore items moved there. From an item's menu, you can also inspect permissions, see previous versions, or create a tar.gz archive. ZIP and supported TAR extraction need Python 3 on the server. Extraction accepts regular files and directories.

## Where your data lives

The data folder is `~/EdgePane` by default and can be changed in Preferences. See [Security and privacy](security.md#data-folder) for what it contains.
