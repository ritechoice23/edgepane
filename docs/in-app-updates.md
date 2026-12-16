# In-app updates

EdgePane checks GitHub Releases a few seconds after launch and every six hours while it is open. When a newer
signed version exists it downloads in the background (Settings → Updates can turn that off, in which case a
corner card offers **Download update**). A small pill in the bottom-right corner shows progress throughout.

Once the update is ready, **Restart now** installs it and reopens EdgePane. Otherwise it installs quietly when
you quit. Nothing restarts, and no server connection closes, without that. **Skip this version** hides a release
until a newer one appears or you check manually.

## Why signing is required

Tauri verifies every update against the public key in `src-tauri/tauri.conf.json` (`plugins.updater.pubkey`).
This cannot be turned off, so an update can only come from whoever holds the matching private key.

## Keys

- Public key: `~/.tauri/edgepane.key.pub`, already embedded in `tauri.conf.json`. Safe to share.
- Private key: `~/.tauri/edgepane.key`. **Secret. Back it up.** If it is lost, installed copies can never be updated again.

The private key is never committed (`*.key` is git-ignored). To sign in GitHub Actions, add the file's contents as a
repository secret named `TAURI_SIGNING_PRIVATE_KEY`. The key has no password.

## Platforms

| Platform | In-app update file | Also published for manual install |
| --- | --- | --- |
| Windows x64 | `EdgePane_X.Y.Z_x64-setup.exe` | the same installer |
| macOS (Apple Silicon and Intel, one universal build) | `EdgePane_X.Y.Z_universal.app.tar.gz` | `EdgePane_X.Y.Z_universal.dmg` |
| Linux x64 | `EdgePane_X.Y.Z_amd64.AppImage` | `.deb` and `.rpm` |

Only an AppImage can replace itself on Linux. A `.deb` or `.rpm` install is told a new version exists and offers
**Download from GitHub** instead of downloading it. On Windows the installer closes and reopens the app; on macOS and
Linux EdgePane restarts itself once the update is in place.

## Publishing an update (GitHub Actions)

Never replace files on a release that is already the latest. The workflow only ever creates a **draft**.

1. Bump the version in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`, and add notes under
   `## X.Y.Z` in `CHANGELOG.md` (the update card shows the first eight lines).
2. Push a tag: `git tag vX.Y.Z && git push origin vX.Y.Z`. `.github/workflows/release.yml` then checks that the tag and
   the three version files agree, builds Windows, macOS and Linux, writes one `latest.json` covering all of them, and
   verifies every file against its signature and the public key in `tauri.conf.json`.
3. Open the draft release, check the files, and publish it. It must be the latest release and not a pre-release,
   because the app reads `releases/latest/download/latest.json`.

To prove all three platforms build without publishing anything, run the workflow from the Actions tab
(**Release → Run workflow**). It does everything except create the release.

Repository secrets:

- `TAURI_SIGNING_PRIVATE_KEY` (required): the updater key above.
- `APPLE_CERTIFICATE` (base64 `.p12`), `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`,
  `APPLE_PASSWORD` (an app-specific password) and `APPLE_TEAM_ID` (optional): sign and notarize the macOS app with an Apple
  Developer ID. Without them the app is signed ad hoc. It runs, but macOS asks each person to approve it once under
  System Settings → Privacy & Security.

## Releases are built only by GitHub Actions

Do not build and upload installers from a personal computer. A hand-made `latest.json` would list one platform, and
the other platforms would stop seeing updates. Installers from `npx tauri build` on your machine are for testing only.

If a release job fails, fix the cause and push a new tag, or re-run the failed jobs from the Actions tab while the
release is still a draft. Never edit files on a published release.

## First installs

Versions before 0.1.1 contain no updater. Anyone on 0.1.0 must install 0.1.1 by hand once; from then on updates arrive by themselves.
