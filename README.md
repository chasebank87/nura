# Nura

Nura keeps an insurance agent's book of customers on their Mac, encrypted.
It is built with Tauri, SvelteKit and shadcn-svelte. It connects to nothing,
except an optional download of public Medicare plan files from www.cms.gov,
which stays off until the user turns it on.

OpenSpec holds the plan in `openspec/changes/build-local-desktop-app` and
`openspec/changes/scan-printouts`.

```sh
bun install
bun run check
bun run test
bun run tauri dev
openspec validate --all --strict
```

The Rust tests run from `src-tauri` after `bun run build`:

```sh
cd src-tauri
cargo test
cargo clippy --all-targets -- -D warnings
```

In a debug build, `NURA_DATA_DIR` points the app at another data folder.

## Intel and Apple silicon

The app needs macOS 13.3 or later. One universal build runs on both kinds of Mac:

```sh
rustup target add x86_64-apple-darwin aarch64-apple-darwin
UNSIGNED=1 scripts/package-macos.sh
```

This writes an unsigned disk image to `dist/` for testing on your own Mac.
Homebrew's Rust can't build for the other kind of Mac, so this needs rustup.
Touch ID needs a Mac with a Secure Enclave and a sensor. Other Macs use the
passphrase.

`RELEASING.md` describes signed releases and the Homebrew cask.

## License

MIT. See `LICENSE`.
