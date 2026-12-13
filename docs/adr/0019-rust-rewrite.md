# 0019 — Full Rust Rewrite

## Status

Accepted. Supersedes the TypeScript/Ink implementation (see earlier ADRs for
the original architecture decisions, which remain valid as behavior specs).

## Decision

Rewrite Open Omni from scratch in Rust as a single-binary crate at the
repository root (`Cargo.toml`, `src/*.rs`):

- `tokio` for async subprocess/network orchestration; `reqwest` (rustls)
  replaces the hand-written Node proxy-fetch CONNECT tunnel and the native
  Instagram/Bluesky HTTP resolvers.
- `ratatui` + `crossterm` replaces Ink/React. The phase machine (input,
  probing, picking, playlist scope/items/quality, downloading, done, error,
  confirm-overwrite) is preserved; hotkeys are unchanged.
- Hand-written argument parsing (`src/args.rs`) preserves the TS flag set and
  error strings byte-for-byte, including custom `--completion` scripts.
- `config.json`, `ledger.json`, and `history.json` formats and the
  `~/.open-omni/bin` engine layout are unchanged for invisible migration.

## Consequences

- No Node.js requirement; distribution is prebuilt binaries via
  `install.sh`, a cargo-based Homebrew formula, and generated winget
  manifests (`src/distribution.rs`).
- npm/npx/Homebrew-node publishing paths are retired.
- Known gap: the npm `ffmpeg-static` fallback has no Rust equivalent yet;
  system `ffmpeg` or `~/.open-omni/bin/ffmpeg` is used.
