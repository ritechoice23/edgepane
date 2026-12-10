# Security and privacy

To report a vulnerability privately, see [SECURITY.md](../SECURITY.md).

## What EdgePane protects

- **Host keys** are pinned on first use (`known_hosts.json` in the data folder). A changed key blocks the connection and explains why.
- **Saved logins are opt-in.** The "Save the login" box is off by default. If you tick it, the password, key passphrase, sudo password or private key is stored in an encrypted vault (`vault.edgevault` in the data folder), protected by a master password you choose and a recovery key shown once. Nothing is stored unless you opt in.
  - "Remember on this computer" (also off by default) additionally keeps the vault key in the Windows Credential Manager so the app can unlock itself on that PC. "Forget this computer" removes it.
  - The vault locks after the idle time set in Preferences.
- **Commands** run over plain SSH. Passwords are never put on a command line, and file edits are written atomically so a dropped connection cannot leave a half-written config.
- **Change history and restore.** Every action taken through EdgePane is logged. Each time you edit a config file, the previous version is kept (the last 30 per file by default, adjustable in Preferences). Restoring an old version saves the current one first, so a restore can be undone. Service actions, package installs and commands are logged but cannot be reverted automatically.
- **Lockout protection.** Firewall changes that could cut off your SSH port ask for confirmation first, and the signed-in account cannot be disabled, deleted or stripped of admin from Users & Groups.
- **AI agents** are optional and off by default. See [AI agents](ai-agents.md).

## Data folder

Default `~/EdgePane`, changeable in Preferences. It holds:

- saved servers (no secrets)
- the vault
- host keys
- an audit log of every action taken through EdgePane
- previous versions of config files you edited
- metric history

Passwords are only ever written inside the vault.

## Technical details

- **Vault** (`vault.edgevault`): Argon2id key derivation from the master password, XChaCha20-Poly1305 encryption, and a recovery key shown once. "Remember on this computer" keeps the vault key in the OS credential store.
- **Remote commands**: run over plain SSH exec (no SFTP). Every value placed in a remote shell command is single-quoted, and passwords are sent on stdin, never on a command line.
- **File edits**: written atomically (temporary file, then move), so a dropped connection cannot leave a half-written config.
