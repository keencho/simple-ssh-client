# Simple SSH Client

A small SSH/SFTP client for Windows that I built for myself. Native Rust app on [GPUI](https://www.gpui.rs/).

Not a polished product, just something I use day to day. Sharing the source in case it's useful to anyone.

## Features

- Tabs and split panes, drag tabs to reorder or merge
- Key auth and password auth (passwords stored in Windows Credential Manager)
- Jump host, with key or password
- SFTP file panel: browse, download, upload by drag and drop, rename, delete
- Sessions and folders: add, edit, copy, delete, export and import
- Command palette, editable shortcuts, light and dark themes
- Save terminal output, optional verbose connection log
- Korean and English
- Auto update from GitHub Releases

Terminal sessions run Windows OpenSSH (`ssh.exe`). File transfer uses its own SFTP connection.

## Install

Download `Simple SSH Client_<version>_x64-setup.exe` from the [releases page](https://github.com/keencho/simple-ssh-client/releases). It installs per user into `%LOCALAPPDATA%\Simple SSH Client` and updates itself.

Data lives in `%USERPROFILE%\.simple-ssh-client` (sessions, settings, logs). Versions 1.x (Tauri) used the same folder and the same saved passwords, so updating from 1.x keeps everything.

## Build

Requires Rust (stable) on Windows.

```sh
cd native
cargo run -p ssh-gui --bin simple-ssh-client     # dev build, data in %USERPROFILE%\.simple-ssh-client-dev
cargo test --workspace
cargo build --release -p ssh-gui
cargo packager --release -p ssh-gui              # installer, needs: cargo install cargo-packager --locked --version 0.11.8
```

Layout:

- `native/crates/ssh-core`: sessions file, ssh arguments, SFTP, passwords, update check, translations
- `native/crates/ssh-term`: terminal (alacritty_terminal + ConPTY)
- `native/crates/ssh-gui`: the app
- `native/vendor/gpui-component`: patched UI components

## Release

Bump `version` in `native/Cargo.toml` and push to `main`. The `Release` workflow builds the installer, signs it with the updater key (repo secrets `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`), and publishes `v<version>` with `latest.json`. Installed apps pick it up on the next check.

## License

MIT.
