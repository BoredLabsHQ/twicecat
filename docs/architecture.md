# Architecture

Twicecat is a Rust workspace split in two halves: a core that knows Matrix and has no window, and an app that draws and knows no Matrix.

## The crates

```mermaid
flowchart TD
    app["<b>app</b><br/>the iced window, <i>twicecat</i>"]
    cli["<b>twicecat-cli</b><br/>text client, in the core crate"]
    core["<b>core</b><br/>Matrix client and calls"]
    ptt["<b>ptt</b><br/>push-to-talk keys and buttons"]
    audio["<b>audio</b><br/>devices and voice processing"]
    video["<b>video</b><br/>capture, colour, quality steps"]
    sdk["matrix-sdk"]
    livekit["livekit"]

    app --> core
    app --> ptt
    cli --> core
    core --> audio
    core --> video
    core --> sdk
    core --> livekit
```

| Path | What |
| --- | --- |
| `crates/core` | The Matrix client and calls, without a window, and the `twicecat-cli` binary |
| `crates/app` | The desktop app, `twicecat` |
| `crates/audio` | Audio devices and the voice engine: mixing, echo cancellation, noise reduction, gain and gate |
| `crates/video` | Video frames, colour conversion on the CPU or the GPU, screen capture and the quality steps |
| `crates/ptt` | Push-to-talk: global keys, mouse buttons and gamepad buttons |
| `crates/perf` | Records performance indicators in tests ([testing.md](testing.md#recording-an-indicator)) |
| `packaging/` | Icons, the desktop entry, AppStream data, the Flatpak and the package configurations |
| `dev/` | Configuration of the local homeserver and the build images |
| `scripts/` | Pinned downloads, the local homeserver, checks and packaging |

**The app never depends on matrix-sdk.** It uses the core's API only, and `scripts/check-app-deps.sh` fails in CI if that changes. The CLI drives the same API, so most behaviour can be tested without a window.

## Commands and events

The core runs on its own tokio runtime. The app sends it commands and gets events back, and neither side waits for the other to finish its work.

```mermaid
sequenceDiagram
    participant UI as iced window
    participant Bridge
    participant Engine as Core engine
    participant HS as Homeserver

    UI->>Bridge: Command, e.g. send a message
    Bridge->>Engine: command channel (32)
    Engine-->>UI: CoreEvent: shown as sending
    Engine->>HS: request through matrix-sdk
    HS-->>Engine: reply, then sync
    Engine-->>UI: CoreEvent: sent
    Note over Engine,UI: events use a channel of 256,<br/>read by an iced subscription
```

- `Command` and `CoreEvent` are in `crates/core/src/api/`. They hold plain types, with no matrix-sdk type in them; `scripts/check-core-api.sh` checks this.
- The engine (`crates/core/src/engine/`) owns the matrix-sdk client and the call. Nothing else touches them.
- `crates/app/src/bridge.rs` connects the two. Events arrive in order, and the window is only drawn again when something changed.

## Joining a call

Calls use MatrixRTC: the homeserver says who is in the call, and a LiveKit server (the SFU) carries the sound and the pictures. Twicecat follows Element Call's protocol, so the two can be in the same call.

```mermaid
sequenceDiagram
    participant T as Twicecat
    participant HS as Homeserver
    participant JWT as lk-jwt-service
    participant SFU as LiveKit SFU
    participant P as Other participants

    T->>HS: schedule "I left", delayed
    Note right of HS: sent by the server if<br/>Twicecat crashes or goes offline
    T->>HS: call membership (state event)
    T->>HS: OpenID token request
    HS-->>T: OpenID token
    T->>JWT: OpenID token
    JWT-->>T: LiveKit access token
    T->>SFU: connect and publish the microphone
    T->>P: media key, encrypted to each device
    P->>T: their media keys
    SFU-->>T: their sound and video, end-to-end encrypted
```

- The delayed leave (MSC4140) comes first, so a crash never leaves a ghost in the call. Twicecat keeps pushing it back while the call runs. On a homeserver without delayed events the call still works, but a crash leaves the membership until it expires.
- In an encrypted room the media is encrypted with a key per participant. The SFU forwards it and cannot read it.
- Participants may use different SFUs. Twicecat publishes on its own homeserver's and only listens on the others.
- The code is in `crates/core/src/call/`: `mod.rs` joins, `own_membership.rs` keeps the membership alive, `jwt.rs` gets the token, `e2ee.rs` handles the keys and `sfus.rs` the other SFUs.

## The microphone

Every 10 ms the voice engine takes one frame (48 kHz, mono) through this chain, in `crates/audio/src/chain.rs`:

```mermaid
flowchart TD
    mic([Microphone]) --> hp[High-pass filter]
    hp --> aec[Echo cancellation, AEC3]
    spk([What you hear]) -.->|reference| aec
    aec --> webrtc[WebRTC]
    aec --> rnn[RNNoise]
    aec --> df[DeepFilterNet3<br/>on the CPU or the GPU]
    aec --> none[No noise reduction]
    subgraph ns [Noise reduction: one of these]
        webrtc
        rnn
        df
        none
    end
    webrtc --> agc
    rnn --> agc
    df --> agc
    none --> agc
    agc[Automatic gain, AGC2] --> gain[Input gain, limiter, level meter]
    gain --> gate[Transmit gate]
    gate --> out([To the call])
```

- The gate decides what is sent: when you speak, or while the push-to-talk key is held.
- If DeepFilterNet3 is missing or fails, RNNoise takes over. If the GPU falls behind, the CPU does ([building.md](building.md#what-the-full-build-needs-at-run-time)).

## Video

- **Receiving** works on every system. Pictures are drawn by the GPU.
- **Sending** the camera or the screen is Linux only for now (`VIDEO_CAPTURE` in `crates/core/src/api/video.rs`), through the desktop's portal and PipeWire on Wayland.
- **Encoding** uses the GPU on Linux with an NVIDIA card (NVENC, up to 4K at 30 or 1440p at 60 frames per second), and the CPU otherwise (up to 1080p at 30). [building.md](building.md#hardware-video-encoding-nvidia-linux) says what the build needs for that.

## What is kept on disk

| What | Where |
| --- | --- |
| Access token and database key | The system's keychain (Secret Service, Keychain, Credential Manager) |
| Messages, room state and encryption keys | matrix-sdk's SQLite databases, encrypted |
| Settings | `settings.json` |
| The sidebar's arrangement | One file per account ([sidebar.md](sidebar.md#where-it-is-kept-on-this-device-and-the-two-tags-on-the-homeserver)) |
| Themes | A `themes` folder ([themes.md](themes.md#where-the-folder-is)) |

Tokens, keys and message bodies are never logged, at any level. Tests check for it.
