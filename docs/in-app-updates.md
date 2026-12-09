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

## Publishing an update

Never replace files on a release that is already the latest. Upload everything to a **draft**, check it, then publish.

1. Bump the version in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`, and add notes under
   `## X.Y.Z` in `CHANGELOG.md` (the update card shows the first eight lines).
2. Build with the key:

   ```powershell
   $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content "$HOME\.tauri\edgepane.key" -Raw
   npx tauri build
   ```

3. Create the manifest and check everything agrees:

   ```powershell
   $d = "src-tauri/target/release/bundle/nsis"
   node scripts/create-update-manifest.mjs --installer "$d/EdgePane_X.Y.Z_x64-setup.exe" --signature "$d/EdgePane_X.Y.Z_x64-setup.exe.sig" --version X.Y.Z --repository ritechoice23/edgepane
   node scripts/verify-update-artifacts.mjs --installer "$d/EdgePane_X.Y.Z_x64-setup.exe" --signature "$d/EdgePane_X.Y.Z_x64-setup.exe.sig" --manifest "$d/latest.json" --version X.Y.Z
   ```

4. Create a **draft** release for tag `vX.Y.Z` with the installer, the `.sig` and `latest.json` attached, then publish
   it. The app reads `releases/latest/download/latest.json`, so the published release must be the latest one and
   must not be marked as a pre-release.

## First installs

Versions before 0.1.1 contain no updater. Anyone on 0.1.0 must install 0.1.1 by hand once; from then on updates arrive by themselves.
