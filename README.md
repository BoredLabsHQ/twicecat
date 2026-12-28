# Twicecat

[![CI](https://github.com/BoredLabsHQ/twicecat/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/BoredLabsHQ/twicecat/actions/workflows/ci.yml)
[![Licence: GPL-3.0-or-later](https://img.shields.io/badge/licence-GPL--3.0--or--later-8e5cff)](LICENSE)

A native desktop client for [Matrix](https://matrix.org), written in Rust with [iced](https://iced.rs). It shares rooms, encryption and calls with Element, without a webview, on Linux (Wayland and X11), Windows and macOS.

![The main window: a space with its channels, a conversation with a picture and reactions, and a voice call in the corner](docs/images/room.png)

> [!NOTE]
> Twicecat is alpha software, and calls and video are its youngest parts. See [Status](#status).

## Features

**Chat**
- Rooms, direct messages, threads, replies, edits, reactions, mentions and markdown
- Pictures and files, desktop notifications and a tray icon
- Spaces with folders, and a room list you arrange in your own sections

**Encryption**
- End-to-end encryption, device verification and cross-signing
- Key backup and recovery, and a page to manage your sessions

**Calls**
- Voice and video calls that work with Element Call, and voice rooms you drop into
- Push-to-talk on a global key, a mouse button or a gamepad button
- Echo cancellation, and noise reduction on the CPU or the GPU
- Screen and camera sharing (sending is Linux only for now; watching works everywhere)

**Yours to adjust**
- Every shortcut can be changed, the text can be made larger, and colour themes are small JSON files

| A call with a shared screen | The same call in a custom light theme |
| --- | --- |
| ![A voice room with a shared screen, three people and the chat below](docs/images/call.png) | ![The same window in the Daylight example theme](docs/images/light.png) |

| Voice & audio settings | Keyboard settings |
| --- | --- |
| ![Settings, Voice & audio: devices, volume, how you talk and noise reduction](docs/images/settings.png) | ![Settings, Keyboard: each shortcut with its keys and Reset and Clear buttons](docs/images/keyboard.png) |

## Install

Download a package from the [Releases page](https://github.com/BoredLabsHQ/twicecat/releases):

| System | Packages |
| --- | --- |
| Linux, x86_64 and arm64 | AppImage, `.deb`, `.rpm`, Flatpak, `.tar.zst` |
| Windows, x64 | MSI |
| macOS, Apple Silicon | DMG |

- The packages are not signed yet, so Windows and macOS warn when you open them. `SHA256SUMS.txt` on the release page lets you check a download.
- On x86_64, Twicecat needs a CPU with AVX2 (x86-64-v3, most since 2015). It says so at start if yours is older.
- The `.deb`, `.rpm`, `.tar.zst` and AppImage need glibc 2.39: Ubuntu 24.04, Debian 13, Fedora 43 or newer. The Flatpak brings its own.

## Run from source

You need Rust (rustup picks the pinned version) and a C++ toolchain; on Linux, clang 21 or newer and a few development packages. [Building](docs/building.md) lists them per system.

Fetch libwebrtc once. The script checks it against a pinned hash:

```bash
scripts/fetch-libwebrtc.sh
```

Then build and start the app. `--release` matters for calls, because the audio chain is much slower in a debug build:

```bash
cargo run --release -p twicecat-app
```

| Option | What it does |
| --- | --- |
| `--homeserver <url>` | Uses this homeserver instead of finding it from the user ID |
| `--ephemeral` | Keeps secrets in memory and the data in a temporary folder, deleted on exit |
| `--data-dir <path>` | Keeps the data in this folder instead of the system's usual one |

`twicecat-cli` is a text client on the same core, for scripts and tests: `cargo run -p twicecat-core --bin twicecat-cli -- --help`. Don't run it and the app on the same data folder at once.

## Documentation

| To | Read |
| --- | --- |
| Arrange spaces, folders and rooms | [The sidebar](docs/sidebar.md) |
| Make a colour theme | [Custom colour themes](docs/themes.md) |
| Look up shortcuts, contrast, zoom and known limits | [Accessibility](docs/accessibility.md) |
| Build, package and release | [Building](docs/building.md) |
| Understand how the code fits together | [Architecture](docs/architecture.md) |
| Run the tests and the local homeserver | [Testing](docs/testing.md) |

[docs/](docs/README.md) has the full index.

## Status

| Area | State |
| --- | --- |
| Chat, spaces, threads, notifications | In place |
| End-to-end encryption, verification, recovery | In place |
| Voice calls, push-to-talk | Experimental |
| Video and screen sharing | Experimental; sending on Linux only |
| Noise reduction on the GPU | Experimental |
| Packages | Published as pre-releases, not signed |
| Screen readers | [Not supported](docs/accessibility.md#screen-readers-not-supported): iced has no accessibility tree yet |

Tests cannot check rendering, audio devices, Wayland hotkeys or system dialogs. Those are checked by hand, and [`PROGRESS.md`](PROGRESS.md) lists what was checked and what is still open.

## Contributing

Every commit passes these checks:

```bash
cargo fmt --all
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace
```

Commits are [Conventional Commits](https://www.conventionalcommits.org), one per step. [`AGENTS.md`](AGENTS.md) has the rules for people and coding agents, and [Testing](docs/testing.md) explains what CI runs. Test only against the [local homeserver](docs/testing.md#the-local-homeserver), never with a real account.

## Security

Please report a vulnerability privately, through **Report a vulnerability** on the [Security tab](https://github.com/BoredLabsHQ/twicecat/security), not in a public issue. Twicecat must never log access tokens, keys or message bodies, so a secret in a log is a vulnerability too. [`SECURITY.md`](SECURITY.md) has the details.

## Licence

GNU General Public License, version 3 or later: see [`LICENSE`](LICENSE).

Twicecat bundles the Inter typeface under the SIL Open Font License 1.1 ([`THIRD-PARTY-NOTICES.md`](THIRD-PARTY-NOTICES.md)). The noise reduction models, ONNX Runtime, libwebrtc and NVIDIA's CUDA files are not in the repository: the `scripts/fetch-*.sh` scripts download them under their own licences, each checked against a pinned SHA-256. The packages carry the notices for everything they bundle.
