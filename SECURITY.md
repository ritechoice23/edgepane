# Security policy

EdgePane runs commands as root or via `sudo` on servers you connect to, so security reports are taken seriously.

## Reporting a vulnerability

Please **do not open a public issue**. Report privately through GitHub's
"Report a vulnerability" button on the repository's Security tab (private vulnerability reporting), or email daramolatunde23@gmail.com.
Include the version, what you did, what you expected and what happened. You will get an acknowledgement within a few days.

## In scope

- Host-key verification bypasses or mismatch handling
- Vault, master password, recovery key and OS-keyring handling; secrets appearing in logs, audit files or the UI
- Commands built from file paths or user input that can run something unintended on a server
- The local agent interface (off by default; loopback only; bearer token)
- Tauri permissions, the content security policy, or anything that lets web content reach the system

## Supported versions

Only the latest release receives security fixes while the project is in preview.

## What EdgePane stores

See [Security and privacy](docs/security.md) for the overview. Technical details:

- **Vault** (`vault.edgevault`): Argon2id key derivation from the master password, XChaCha20-Poly1305 encryption, and a recovery key shown once. "Remember on this computer" keeps the vault key in the OS credential store.
- **Remote commands**: run over plain SSH exec (no SFTP). Every value placed in a remote shell command is single-quoted, and passwords are sent on stdin, never on a command line.
- **File edits**: written atomically (temporary file, then move), so a dropped connection cannot leave a half-written config.
