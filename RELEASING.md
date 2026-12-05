# Releasing

A tag `v<version>` builds one universal Nura.app, signs it with Developer ID,
notarizes and staples it, and puts the disk image and `SHA256SUMS.txt` on a
draft GitHub release. `.github/workflows/release.yml` does the work, using
`scripts/package-macos.sh`.

## Secrets

Store these in the `release` environment with `gh secret set NAME --env release`,
not as repository secrets. If a name exists in both places, the environment's
copy wins, so a fix saved as a repository secret has no effect.

| Secret | Value |
|---|---|
| `APPLE_DEVELOPER_ID_APP_P12` | The Developer ID Application certificate and its private key, as a base64 `.p12` |
| `APPLE_P12_PASSWORD` | The password of that `.p12` |
| `APPLE_API_KEY_P8` | An App Store Connect API key for notarization, as base64 or as the PEM text |
| `APPLE_API_KEY_ID` | That key's ID |
| `APPLE_API_ISSUER` | The Issuer ID above the key list, a UUID (not the key ID) |

Make the `.p12` with `base64 -i identity.p12 | pbcopy`. The API key needs the
Developer role at least.

## Environment protection

In Settings, Environments, `release`:

- Deployment branches and tags: selected tags only, with the rule `v*`.
- Required reviewers: yourself. The package job waits for approval.
- Do not allow administrators to bypass the rules.

Protect `v*` tags in a tag ruleset too, so only you can push them.

## Tag flow

1. Set the same version in `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`
   and `package.json`, and merge that to `main` with CI green.
2. Tag and push:

   ```sh
   git tag -s v0.1.0 -m "Nura 0.1.0"
   git push origin v0.1.0
   ```

3. The workflow refuses a tag that doesn't match `tauri.conf.json`, then waits
   for approval of the `release` environment. It doesn't run the tests again,
   so tag a commit whose checks passed on `main`, on Intel and Apple silicon.
4. When the draft release appears, download the disk image, check it on a Mac,
   and publish the release. A tag with a hyphen, such as `v0.2.0-beta.1`, is
   marked as a pre-release.

## Homebrew cask

The tap is a separate repository, `chasebank87/homebrew-nura`, with the cask
at `Casks/nura.rb`. `packaging/homebrew/tap/Casks/nura.rb.template` is its
source. After publishing a release, fill in the version and checksum:

```sh
version=0.1.0
sha=$(curl -fsSL "https://github.com/chasebank87/nura/releases/download/v$version/Nura-$version-universal.dmg" | shasum -a 256 | cut -d' ' -f1)
sed -e "s/@VERSION@/$version/" -e "s/@SHA256@/$sha/" packaging/homebrew/tap/Casks/nura.rb.template > ../homebrew-nura/Casks/nura.rb
```

The checksum must match the line for the disk image in the release's
`SHA256SUMS.txt`. Then check and push the tap:

```sh
cd ../homebrew-nura
brew style Casks/nura.rb
brew audit --cask --strict chasebank87/nura/nura
git commit -am "nura $version" && git push
```

Users install with `brew install --cask chasebank87/nura/nura`.

When you change the version, also set `CFBundleShortVersionString` in `src-tauri/Info.plist` to the same version without its pre-release part, such as `0.1.0` for `0.1.0-beta.1`, and raise `bundle.macOS.bundleVersion` in `tauri.conf.json` by one. A test checks the first.
