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

See "Security and privacy" in the [README](README.md).
