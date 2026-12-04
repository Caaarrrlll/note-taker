# Releasing

## One-time setup: the update signing key

Installed apps only accept updates signed with the project's updater key.

- **Private key:** `%USERPROFILE%\.tauri\note-taker-updater.key`, outside the repo. **Back it up somewhere safe.** If it's lost, installed apps can no longer be updated automatically, and everyone has to reinstall once from a new key.
- **Public key:** the `plugins.updater.pubkey` value in `apps/desktop/tauri.conf.json`. It's committed.
- **GitHub:** the release workflow reads the private key from the repo secret `TAURI_SIGNING_PRIVATE_KEY`. Set it once:

  ```powershell
  # PowerShell
  Get-Content -Raw "$env:USERPROFILE\.tauri\note-taker-updater.key" | gh secret set TAURI_SIGNING_PRIVATE_KEY --repo Caaarrrlll/note-taker
  ```

  ```sh
  # Bash
  gh secret set TAURI_SIGNING_PRIVATE_KEY --repo Caaarrrlll/note-taker < "$USERPROFILE/.tauri/note-taker-updater.key"
  ```

The key has no password (`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` is empty). `cargo make bundle` reads the key file directly, so local builds produce signed update files as well.

## Cutting a release

1. Bump the version in `apps/desktop/tauri.conf.json`, `package.json` and the root `Cargo.toml` (`[workspace.package]`). They must match.
2. Commit, then tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`.
3. `release.yml` builds:
   - Windows `.msi` + `.exe`, plus a portable `.zip` (exe + `portable.txt`)
   - Linux `.deb`, `.rpm` and AppImage
   - the `.sig` signatures and `latest.json` for the updater
   - the container image on GHCR

   The installers, signatures and `latest.json` go into a **draft** release.
4. When every build has succeeded, the `publish` job makes the release public automatically. Installed apps (v0.2.0 and later) see the update on their next start, or through **Check for updates…** in the space menu. If a build fails, the release stays a draft and nothing is offered.

To go back to reviewing each release by hand, remove the `publish` job from `release.yml`; releases then stay drafts until you publish them. Drafts are invisible to the updater: it reads `releases/latest/download/latest.json`, which only resolves the latest *published* release.

## Which installs update themselves

- **Windows:** both the NSIS `.exe` and the `.msi` update in place. The installer closes the app and runs in passive mode.
- **Windows portable `.zip`:** doesn't update itself. The app sees `portable.txt` next to the exe and skips update checks, because the updater would run the installer and add a second, installed copy.
- **Linux:** only the AppImage updates itself. `.deb` and `.rpm` installs update through a new package.
- **v0.1.0** has no updater. Install v0.2.0 once by hand; it updates itself after that.
