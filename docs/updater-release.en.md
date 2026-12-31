# Publishing and Automatic Updates

The client reads the [latest stable manifest](https://github.com/qingmiao-tech/vitality-keeper/releases/latest/download/latest.json). Checks time out without interrupting offline breaks. Before downloading, the client rechecks the version the user accepted and the project release URL. Only a download verified by Tauri can reach the installer. Finishing a download is not successful verification. An active break prevents installation.

## Maintainer Workflow

1. Synchronize both npm version files, the Cargo manifest and lockfile, Tauri configuration including the fourth WiX version component and the dashboard fallback version. Update the changelog and `docs/release-notes-vX.Y.Z.md`. Run `node scripts/release-assets.mjs version vX.Y.Z`, `npm test`, Rust tests and native checks.
2. Configure Actions secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. The public key is in the Tauri configuration. Never commit secrets or local signing paths. Apple credentials are separate, as documented in [the workflow guide](./macos-release-workflow.md).
3. Only push a release tag after approval. The existing `.github/workflows/macos-release.yml` is now a single cross-platform workflow. Tag pushes publish by default. Manual runs default to draft and require the tagged commit. Do not publish a Windows-only release in parallel. Prereleases never replace the latest stable release.
4. Each target checks version and architecture. Build NSIS and MSI for Windows x64, plus DMG and app updater archives for Apple Silicon and Intel. After all targets succeed, `verify_update` uses the same public key and minisign library as the client for the four signed packages. Generate a single `latest.json` with five compatible platform keys, plus `SHA256SUMS`.
5. Upload to a draft. Check GitHub asset count, names, URLs, state, sizes and SHA-256 digests before publishing. After publication, verify discovery, download, upgrade, settings and shortcut retention from the prior release on each platform. Apple notarization, Windows code signing and Tauri update signatures are distinct.

## Local Checks

On Windows, `npm run build:release` creates the local installers and `bundle/updater/latest.windows.json` for preview only. Never publish it as the cross-platform manifest. For an independent check, download the three CI artifacts to a clean staging directory.

```powershell
cargo build --locked --manifest-path src-tauri/Cargo.toml --example verify_update
node scripts/release-assets.mjs prepare staged src-tauri/target/debug/examples/verify_update.exe
node scripts/release-assets.mjs verify-remote staged
```

`prepare` expects fresh bundles and signatures only and will not overwrite a manifest. `verify-remote` is read-only and runs after upload against a matching draft. GitHub may assign a temporary `untagged-...` URL segment to the draft. Every attachment must use that same segment. The updater manifest always uses the actual version tag. After publication, run `node scripts/release-assets.mjs verify-published staged` to check the canonical URLs and all asset digests. Temporary URLs are no longer accepted.

On interruption, inspect the draft and original CI artifacts first. Retrieve the original manifest and hashes instead of regenerating a different timestamp. Investigate any mismatch and obtain maintainer approval before repairing published assets. If a bad stable release has already shipped, restore the last verified release as Latest and ship a higher corrective version.
