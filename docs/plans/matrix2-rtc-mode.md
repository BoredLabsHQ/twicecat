# Matrix 2.0 MatrixRTC Mode Plan
Status: APPROVED

## Goal
Twicecat and Element Call members in "Matrix 2.0" MatrixRTC mode end up in the same call (issue #17). Today Twicecat sends and reads Compatibility-mode `org.matrix.msc3401.call.member` state events only. It cannot see Matrix 2.0 members (sticky `m.rtc.member` events, MSC4354), and they cannot see it.

After this work Twicecat:
- reads sticky `m.rtc.member` memberships alongside the state ones, for the call pill, the participants panel, the multi-SFU subscriptions, the key distribution, ringing and the room list counts;
- can send its own membership as a sticky event, with a sticky delayed leave so a crash still leaves;
- sends the encryption keys that sticky members expect;
- sends `m.rtc.notification` as a sticky event where the server supports it, and honours a closed `org.matrix.msc4143.rtc.slot`;
- lets the user pick the MatrixRTC mode in the call settings: Automatic (the default), Compatibility, or Matrix 2.0 when the homeserver supports sticky events.

The mode logic stays in `crates/core`. The app only sends the setting and shows what the core reports, through the command and event API (AGENTS.md rule 7). Plan decision 10 of `docs/plans/phase6-calls.md` is closed by this work.

Branch `feat/matrix2-rtc-mode`. One commit per task: `feat`/`docs` only, trailer `Step: rtc2.N`, `PROGRESS.md` updated in the same commit (AGENTS.md rule 5).

## Facts verified while planning (2026-12-11)
Sources:
- matrix-sdk, matrix-sdk-base and matrix-sdk-ui 0.20.0 (the extracted crates);
- ruma 0.18.0, ruma-events 0.36.0 and ruma-client-api 0.26.0 (from crates.io);
- Synapse, from the local `matrixdotorg/synapse:v1.164.2` image;
- matrix-js-sdk at `3821d897`, the commit that Element Call v0.30.1 pins;
- Element Call v0.30.1, the latest release (2026-12-07).

Implementers re-check each item in the registry once Task 1 has locked the versions (AGENTS.md rule 2).

**SDK 0.20.0 (`unstable-msc4354`)**
- **Sending:**
  - `Room::send_raw(..)` returns `SendRawMessageLikeEvent`, with `.with_sticky_duration(Duration)` (clamped to 1 h) and `.into_delayed(Duration)`. The two combine: the event becomes sticky when the server sends it (`room/futures.rs:198`, `:251`).
  - The delayed form posts to the new MSC4140 endpoint `PUT /_matrix/client/unstable/org.matrix.msc4140/rooms/{room}/delayed_event/{type}/{txn}` (`ruma-client-api` `send_delayed_event::msc4140`) and returns a `delay_id`.
  - A delayed event in an encrypted room is encrypted when it is scheduled. Members who join later cannot decrypt it (SDK doc on `into_delayed`).
- **Server support and delayed events:**
  - `Client::supports_sticky_events()` checks `unstable_features` for `org.matrix.msc4354` (`client/mod.rs:3316`).
  - `Client::update_delayed_event(id, action, config)` now sends the access token itself (`client/mod.rs:3341`; `msc4140_v2` with `force_auth`).
- **Reading:**
  - `Room::sticky_events()` returns a `StickyEvents` (base `room/mod.rs:160`) with `live()`, `unexpired()` and `subscribe()`. The broadcast carries `StickyEventsUpdate { added, updated, removed }`, and a subscriber that falls behind gets `RecvError::Lagged`.
  - The map is keyed by `(sender, type, content.msc4354_sticky_key | sticky_key)`. The entry that expires last wins. A content holding only the sticky key is a tombstone, which is not live (`sticky/extract.rs:197`).
  - Encrypted sticky events are decrypted when their room key arrives. Nothing is persisted: the server re-sends live sticky events on a new connection.
  - The `sticky` module is public in `matrix-sdk-base`, but `matrix-sdk` does not re-export it (`lib.rs:27`). The code therefore uses these values without naming their types. If a type must be named, that adds `matrix-sdk-base` as a direct dependency: stop and ask.
- **Sync:** `RoomListService::new_with` turns on the MSC4480 sliding sync extension `org.matrix.msc4354.sticky_events` under the feature (`room_list_service/mod.rs:183`). Twicecat syncs through `SyncService`, which uses it.
- **Feature chain:** `matrix-sdk-ui/unstable-msc4354` → `matrix-sdk/unstable-msc4354` → `matrix-sdk-base/unstable-msc4354` → `ruma/unstable-msc4480`, which implies `unstable-msc4354`.
- **Breaking changes Twicecat will hit** (the compiler gives the full list; the others are in the 0.20.0 changelogs):
  - `delayed_state_event::unstable` → `delayed_state_event::msc4140`;
  - `update_delayed_event::{unstable_v1, unstable_v2}` → `{msc4140_v1, msc4140_v2}`;
  - `Room::send_state_event_raw` now returns a `SendRawStateEvent` future;
  - `Client::event_cache()` now returns an `Option`;
  - `Room::fully_read_event_id` has been removed;
  - `EventTimelineItem::reactions()` has moved.
- MSRV is 1.96; the toolchain is 1.97.1.

**ruma 0.18 has no `m.rtc.member` content type.** `ruma-events` 0.36 has `rtc::{notification, decline}` and `sticky::{StickyObject, StickyDurationMs}`, nothing for `m.rtc.member`. Twicecat already builds and parses memberships as JSON (`call/membership.rs`), and the sticky format is handled the same way, in `crates/core` only.

**Synapse v1.164.2**
- Sticky events are behind `experimental_features.msc4354_enabled` (`config/experimental.py:302`).
- The new delayed-event endpoint exists (`rest/client/room.py:532`). It takes `org.matrix.msc4354.sticky_duration_ms` and refuses sticky state events.
- The sliding sync extension is served (`rest/client/sync.py:1157`).
- `/versions` is built in the Rust extension. Its string table has `org.matrix.msc4354` next to `msc4354_enabled`, so the flag is probably advertised only when that setting is on. Task 2 proves it with a test.
- `dev/synapse/start.sh` writes the experimental section only when it generates a fresh `homeserver.yaml`, so existing volumes need an idempotent edit.

**What Element Call v0.30.1 sends in Matrix 2.0 mode.** Sources: js-sdk `StickyEventMembershipManager` (`MembershipManager.ts:1437-1530`) and `membershipData/rtc.ts`; EC `sdk/src/RTCParticipation.ts:139` and `matrixrtc/joinJsSdkSession.ts:88`.
- **Modes:** only `compatibility` (the default) and `matrix_2_0`. Legacy is gone. Element shows the choice as a developer setting.
- **Join:** a sticky `m.rtc.member` (the stable type), sticky for 60 min, re-sent before the hour ends (5 s headroom). The content:
  - `slot_id: "m.call#ROOM"`;
  - `application: { type: "m.call", ...app data, intent? }`;
  - `member: { user_id, device_id, id: <uuid v4 per join>, membership: "join" }`;
  - `transports: { published: [<transport>], can_subscribe: ["m.livekit"] }`. A published `livekit` transport is renamed to type `m.livekit` and keeps its fields (`livekit_service_url`, `livekit_alias`);
  - `msc4354_sticky_key: <member id>`.
- **Leave, and the delayed leave** (sticky, delayed, same key): `{ slot_id, member: { id, membership: "leave" }, msc4354_sticky_key }`. This is not an empty tombstone, so the SDK keeps it as a live entry that readers must ignore.
- **Validity rules** (`checkRtcMembershipData`):
  - `slot_id` starts with `application.type#`;
  - `member.user_id` equals the sender;
  - `member.membership` is `join`;
  - `transports.published` is an array of objects that each have a `type`;
  - a sticky key is present.

  `isValidMembership` adds two more: the same slot, and a sender who is joined to the room.
- **Reading** (`MatrixRTCSession.ts:1040`):
  - Sticky memberships are ignored while the slot is closed: an `org.matrix.msc4143.rtc.slot` state event exists whose `status` is not `open` or whose `application.type` differs (`utils.ts:99`). With no slot event, they count.
  - A state membership whose state key equals a sticky key is dropped, so sticky wins.
  - Neither EC nor js-sdk opens slots by itself: EC v0.30.1 never calls `ensureRtcSlotOpen`.
- **LiveKit identities** (`CallMembership.ts:147-158`):
  - a transport with `livekit_service_url` → `sender:device_id`, as today;
  - a transport with `url` (MSC4195, the homeserver's `/_matrix/client/v1/rtc/livekit/get_token`) → `base64(sha256(json([user, member_id])))`.

  Transport choice: the first `m.livekit`, then the first `livekit`, then the first transport.
- **Keys** (`ToDeviceKeyTransport.ts:104`):
  - sticky members get the stable to-device event `m.rtc.encryption_key` `{ room_id, member_id, media_key { index, key }, member { claimed_device_id } }`;
  - state members keep `io.element.call.encryption_keys`;
  - a received stable event must have a `member_id`.
- **Notification** (`MatrixRTCSession.ts:814`): sent sticky for `lifetime + 20 s` when the server supports it, otherwise as a regular event. Twicecat's current content matches.
- **Declines** are found by relation, or as a sticky `org.matrix.msc4310.rtc.decline` keyed by the notification's event ID (`types.ts:512`).

**Twicecat's call settings (where the mode setting goes)**
- The **Voice & audio card** (`crates/app/src/audio_settings.rs` `AudioPage`, nine pages; `crates/app/src/screens/audio_settings.rs` `page_view`) is the call settings. Two buttons open it:
  - the call bar's settings button, "Audio settings" (`screens/call.rs:647`, `AudioMessage::Open`);
  - main Settings → Voice & audio → the advanced-level button (`settings.rs:743`, "The card has every option: it is for the advanced level").
- It edits `AudioSettings` (`crates/core/src/api/audio.rs:367`), which already crosses the boundary:
  - `Command::UpdateAudioSettings` saves it (`engine/mod.rs:1423`);
  - `CoreEvent::AudioSettings` echoes it back;
  - `call_settings.json` (version 1) persists it, through `#[serde(default)]` and `validated()`.
- The UI gallery (`crates/app/tests/ui_gallery.rs`) has one shot per page, for example `audio-ringtone`.

## Decisions
Provisional until the user approves this revised plan.
- **D1 Target format (was Q1):** only the js-sdk `3821d897` / EC v0.30.1 format above. Older Matrix 2.0 drafts (for example `org.matrix.msc4143.rtc.member`) are not read.
- **D2 Our sticky membership:**
  - EC's content, with a fresh random UUID v4 per join as the member ID (generated with the existing `rand`; no new crate);
  - one transport `{ type: "m.livekit", livekit_service_url, livekit_alias: room_id }`;
  - `application { type: "m.call", intent: <intent> }` (the stable `m.audio` / `m.video`, as js-sdk `toStableCallIntent` writes it);
  - sticky for 60 min, re-sent `REFRESH_MARGIN` (10 min) before the hour ends.

  The LiveKit identity stays `user:device`, with the token from `/sfu/get` as today, because our transport has a `livekit_service_url`.
- **D3 `url`-only transports are out of scope (was Q2).**
  - Members whose only transport has a `url` and no `livekit_service_url` are listed as participants but get no SFU subscription.
  - A debug log names the transport kind, nothing else.
  - A follow-up issue is filed in Task 9: hashed identities need `sha2` as a direct dependency, and the homeserver token endpoint.
- **D4 Mode setting** (from the user's Q3 feedback; replaces the old Q3 and Q4):
  - **Setting:** the MatrixRTC mode is a user setting, `AudioSettings.rtc_mode: RtcModeChoice { Automatic, Compatibility, Matrix2 }`, default `Automatic`. It persists in `call_settings.json` like the other call settings (`#[serde(default)]`, no version bump) and crosses the boundary only through the existing `Command::UpdateAudioSettings` / `CoreEvent::AudioSettings`.
  - **Automatic rule:**
    - Matrix 2.0 when the homeserver supports sticky events, at least one other active member is sticky, and no active member is state-only;
    - Compatibility otherwise, including an empty call (EC's default).
  - **Matrix 2.0 choice without server support:** the call joins in Compatibility mode (logged), and the app shows that Matrix 2.0 is unavailable. The stored choice is kept, because another account's server may support it.
  - **When it applies:** the mode is fixed for one join, rejoins after a lost membership included. A change applies to the next call.
  - **Two new events tell the app what it needs:**
    - `CoreEvent::CallModeSupport { matrix2_available: bool }`, once per session after sync starts;
    - `CoreEvent::CallMode { room_id, mode: RtcMode }`, when a join has chosen its mode (`RtcMode { Compatibility, Matrix2 }`).

  These API additions need the human's approval.
- **D5 Where the setting lives:** a new **"Call mode"** page in the Voice & audio card, after "Announce" and before "Diagnostics". Why there, not on a main Settings page:
  1. The card is Twicecat's call settings, reachable from the call bar during a call.
  2. The card is the advanced level. That fits a protocol choice that Element also treats as a developer option and that Automatic handles for nearly everyone.
  3. Its data (`AudioSettings`) and the command and event that save it already exist, so nothing new crosses the boundary except one field and two events.

  The main Settings → Voice & audio page stays as it is: it already links to the card.
- **D6 Merging:** both membership kinds are always read, whatever our own mode.
  - A device with both kinds counts once, and sticky wins (the js-sdk rule).
  - Sticky members are ordered by their event's `origin_server_ts`.
  - "Active" means live in the SDK map and not a `leave` content.
- **D7 Declines stay regular (non-sticky) events (was Q6).** Ringing still reads sticky declines from other clients, because js-sdk looks for them.
- **D8 Encrypted rooms and the delayed leave (was Q5):** accepted and documented. The sticky delayed leave is encrypted when it is scheduled, so members who join after that cannot decrypt it. If Twicecat crashes, they keep seeing it until the sticky hour ends, as with EC. This goes in PROGRESS.md as an open issue and on the human checklist.
- **D9 Interop (was Q7):** an automated simulated Element Call member, plus a human browser check. No browser driver is added.

## Build load
Every build or test command in this plan runs with `CARGO_BUILD_JOBS=4`, and every test run with `--test-threads=4`, because the user's terminal crashes under load.

The gate for every task:
- `cargo fmt --all`
- `CARGO_BUILD_JOBS=4 cargo clippy --workspace --all-targets -- -D warnings`
- `CARGO_BUILD_JOBS=4 cargo test --workspace -- --test-threads=4`
- `scripts/check-core-api.sh`
- `scripts/check-app-deps.sh`

Integration runs use the local stack (`scripts/stack.sh up -d`, accounts from `.env.test`; AGENTS.md rule 6), one binary at a time: `CARGO_BUILD_JOBS=4 cargo test -p <crate> --test <binary> -- --ignored --test-threads=4`.

### Task 1: Upgrade matrix-sdk, matrix-sdk-ui and matrix-sdk-crypto to 0.20.0
Language: rust
Files: crates/core/Cargo.toml, Cargo.lock, packaging/flatpak/cargo-sources.json, crates/core/src/call/own_membership.rs, crates/core/src/room_list.rs, crates/core/src/security.rs, crates/core/tests/common/mod.rs, crates/core/tests/rtc_stack.rs, any other file the compiler names, deny.toml (only if a new advisory needs triage), PROGRESS.md
Depends on: none
Goal: move to the SDK release with sticky events, with no change in behaviour.
Acceptance criteria:
- `crates/core/Cargo.toml` takes:
  - `matrix-sdk = "0.20.0"` (same features, plus `unstable-msc4354`);
  - `matrix-sdk-ui = { version = "0.20.0", features = ["unstable-msc4354"] }`;
  - `matrix-sdk-crypto = "0.20.0"`.
- `Cargo.lock` has matrix-sdk* 0.20.0 and ruma 0.18.0, ruma-events 0.36.0 and ruma-client-api 0.26.0. No other direct dependency changes version. The lock diff (packages added, removed and changed) is recorded in PROGRESS.md "Pinned versions".
- Every breaking change is fixed with no behaviour change:
  - the renamed delayed-event modules (`delayed_state_event::msc4140`, `update_delayed_event::{msc4140_v1, msc4140_v2}`);
  - `update_delayed_leave` keeps its `force_auth` and its v1 fallback. Its three unit tests (header on all actions, v1 fallback, `M_NOT_FOUND` not retried) pass unchanged.
- The gate passes. `cargo deny check` (the pinned cargo-deny 0.20.2) passes; any new ignore is listed for the human. `scripts/flatpak.sh sources` regenerates `cargo-sources.json`, and `scripts/flatpak.sh check` passes.
- The local stack runs without `msc4354_enabled` for now. On it, the ignored tests `call_signalling`, `call_ringing`, `call_media`, `rtc_stack` and `timeline_live` pass, each run as `CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test <b> -- --ignored --test-threads=4`.
- Commit `feat(core): upgrade matrix-sdk to 0.20.0 with sticky events support`, `Step: rtc2.1`.
Evidence: the five ignored binaries above pass against the local docker stack, as they did before the upgrade. `cargo tree -p twicecat-core -i ruma` shows 0.18.0.

### Task 2: Sticky events on the local Synapse
Language: rust
Files: dev/synapse/start.sh, crates/core/tests/rtc_stack.rs, PROGRESS.md
Depends on: Task 1
Goal: the dev and CI homeserver serves MSC4354, so later tasks are tested end to end.
Acceptance criteria:
- `dev/synapse/start.sh` sets `experimental_features.msc4354_enabled: true` both for a fresh volume (in the generated block) and for an existing one (an idempotent edit on every start, like the `livekit_service_url` line). Starting twice leaves exactly one such key. `shellcheck dev/synapse/start.sh` passes.
- New ignored test in `rtc_stack.rs`: `/versions` `unstable_features` has `org.matrix.msc4354: true`, and `supports_sticky_events()` returns true for a logged-in `matrix_sdk::Client`. If the server does not advertise the flag, stop and ask (AGENTS.md rule 8), because the mode setting depends on it.
- New ignored test in `rtc_stack.rs`: `room.send_raw(..).with_sticky_duration(60 s).into_delayed(18 s)` returns a `delay_id`, and `Client::update_delayed_event(id, Restart, None)` succeeds on it.
- The gate passes.
- Commit `feat(dev): enable sticky events (MSC4354) on the local Synapse`, `Step: rtc2.2`.
Evidence: with an existing volume, `scripts/stack.sh up -d`, then `CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test rtc_stack -- --ignored --test-threads=4` passes, including both new tests. `curl -s localhost:8008/_matrix/client/versions | jq '.unstable_features["org.matrix.msc4354"]'` prints `true`.

### Task 3: Read sticky `m.rtc.member` memberships
Language: rust
Files: crates/core/src/call/membership.rs, crates/core/src/call/participants.rs, crates/core/src/call/watcher.rs, crates/core/src/call/mod.rs, crates/core/tests/call_sticky.rs (new), crates/core/tests/fixtures/ (EC member fixture), crates/core/tests/common/mod.rs, scripts/integration-groups.sh, PROGRESS.md
Depends on: Task 2
Goal: Twicecat sees Matrix 2.0 members everywhere it sees Compatibility ones.
Acceptance criteria:
- **Parsing:** `membership::parse_rtc(sender, event_id, origin_server_ts, expires_at_ms, content)` applies the js-sdk rules above: slot `m.call#ROOM`, `member.user_id == sender`, `membership == "join"`, `transports.published`, a sticky key. It returns a `Membership` with:
  - `member_id = member.id`;
  - `kind: Sticky` (state memberships get `State`);
  - `focus = MultiSfu`;
  - the transport: the first `m.livekit`, then the first `livekit`, that has a `livekit_service_url`;
  - `backend_identity = sender:device_id`.
- **Parser unit tests:**
  - EC's join content, copied verbatim from js-sdk `makeMyMembership` output into a fixture;
  - rejected: the `leave` content, a wrong slot, a `user_id` that is not the sender, a missing sticky key;
  - a `url`-only transport (a member, but no service URL);
  - `m.livekit` preferred over `livekit`.
- **Merging:** `active_memberships` merges the `room.sticky_events().live()` entries of type `m.rtc.member` with the state ones (unit tests on the pure merge function):
  - sticky entries are dropped while the slot is closed (the js-sdk rule, with the slot check shared with `ringing::slot_open`) and when the sender is not joined;
  - one entry per device, sticky first;
  - oldest first, as today.
- **Wake-ups:**
  - `watch_participants` also wakes on `room.sticky_events().subscribe()`, and re-reads after `Lagged`.
  - `CallWatch` counts sticky members, both in `ActiveCall` and in its "the call still has members" rule for rings. It re-counts the rooms whose live sticky map has an `m.rtc.member`, on its 2 s recheck and on `m.rtc.member` timeline events.
- **Integration test `call_sticky.rs`** (ignored; added to the `calls` group in `scripts/integration-groups.sh`; `--check` passes). Alice's core is in a call. Carol, a plain `matrix_sdk::Client`, sends EC's sticky join (60 min) in the same room. Then:
  - alice gets `CallParticipants` with carol, whose `ParticipantId` is `user:device` (her LiveKit identity), not the UUID she chose as `member.id`: another member could copy a UUID to impersonate her;
  - alice's room gets `ActiveCall { participants: 2 }`;
  - carol's sticky `leave` content removes her;
  - a closed `rtc.slot` hides a sticky member;
  - all of this also works in an encrypted room.
- `call_signalling` and `call_ringing` (ignored) still pass.
- Mutation check (recorded in PROGRESS.md): without the sticky merge, the `call_sticky` participants test fails.
- The gate passes.
- Commit `feat(core): read Matrix 2.0 sticky call memberships`, `Step: rtc2.3`.
Evidence: `CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4` passes against the local stack.

### Task 4: The mode setting, and our membership as a sticky event
Language: rust
Files: crates/core/src/api/audio.rs (`RtcModeChoice`, `AudioSettings.rtc_mode`), crates/core/src/call_settings.rs, crates/core/src/call/membership.rs, crates/core/src/call/own_membership.rs, crates/core/src/call/mod.rs, crates/core/src/engine/mod.rs, crates/core/tests/call_sticky.rs, crates/app (only struct-literal fallout, `..Default::default()`), PROGRESS.md
Depends on: Task 3
Goal: with `rtc_mode: Matrix2`, Twicecat's own membership is a sticky `m.rtc.member`, with the same crash safety as today.
Acceptance criteria:
- **The setting (API addition, D4):**
  - `AudioSettings.rtc_mode: RtcModeChoice`, default `Automatic`, `#[serde(default)]`.
  - A `call_settings.json` without the field loads as `Automatic`; an unknown value loads as `Automatic` (unit tests in `call_settings.rs`). `Command::UpdateAudioSettings` saves it and `CoreEvent::AudioSettings` echoes it, unit-tested through the engine like the other fields.
  - Until Task 7, `Automatic` means Compatibility.
  - `Matrix2` on a server where `supports_sticky_events()` is false joins in Compatibility, with a warning log (no IDs).
- **Content:** `membership::rtc_join_content(user, device, member_id, service_url, room_id, intent)` and `rtc_leave_content(member_id)` build the D2 content. Unit test: the join content passes the Task 3 parser, and its fields equal EC's fixture apart from IDs and URLs.
- **Matrix 2.0 join and leave:**
  - joining first schedules a sticky delayed leave (`send_raw(m.rtc.member, leave).with_sticky_duration(60 min).into_delayed(DELAYED_LEAVE)`), then sends the sticky join;
  - `keep_membership` restarts the delayed leave every `DELAYED_LEAVE_RESTART`, and re-sends the join `REFRESH_MARGIN` before the sticky hour ends;
  - when our membership is gone, it rejoins from scratch: fire the old delayed leave, schedule a new one, send a new join with a new UUID;
  - leaving fires the delayed leave, falling back to sending the sticky `leave` content;
  - the existing `Failure` / `RejoinPolicy`, the bounded steps and the `MediaNotice`s are reused unchanged.
- **Compatibility mode is unchanged:** it sends byte-for-byte what it sends today, and its unit tests are unchanged.
- **Integration tests** in `call_sticky.rs`. Alice's core sets `rtc_mode: Matrix2` with `Command::UpdateAudioSettings` before joining.
  - A plain client reads alice's live sticky `m.rtc.member` field by field, and finds no `org.matrix.msc3401.call.member` state for her device.
  - Alice is still listed after 25 s, longer than the 18 s delay. Without the restart task this test fails (mutation recorded).
  - When she leaves, her entry becomes the `leave` content.
  - When alice's core is aborted without leaving, the delayed leave removes her within 18 s plus sync.
  - Alice (Matrix2) and carol (Compatibility) see each other in `CallParticipants` and hear each other's tone through the SFU (virtual audio, as in `call_media`).
- The gate passes.
- Commit `feat(core): add the MatrixRTC mode setting and send sticky memberships`, `Step: rtc2.4`.
Evidence: `CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4` passes against the local stack, including the crash-leave and mixed-mode audio tests.

### Task 5: Call encryption keys for sticky members
Language: rust
Files: crates/core/src/call/e2ee.rs, crates/core/src/call/participants.rs, crates/core/src/call/mod.rs, crates/core/tests/call_sticky.rs, PROGRESS.md
Depends on: Task 4
Goal: encrypted calls work between sticky and state members, in both directions.
Acceptance criteria:
- **Sending:** `Recipient` carries the member kind.
  - Sticky members get our key as `m.rtc.encryption_key` `{ room_id, member_id: <our member id>, media_key { index, key }, member { claimed_device_id } }`.
  - State members still get `io.element.call.encryption_keys`, unchanged.
  - Both are Olm-encrypted with `CollectStrategy::AllDevices`, as today.
- **Receiving:** `m.rtc.encryption_key` is accepted on the same terms as the legacy event: Olm-decrypted, for this room, and claiming the Olm session's device. `member_id` is required. The key is set on the LiveKit identity `sender:claimed_device_id`.
- **Our member ID:** in Matrix 2.0 mode, the join's UUID in both events; in Compatibility mode, `user:device` as today.
- **Unit tests:**
  - stable content built and parsed;
  - a stable event without `member_id`, for another room, or claiming another device, is refused;
  - rotation and joiner rules unchanged.
- **Integration test** (`call_sticky.rs`, encrypted room): alice (Matrix2) and carol (Compatibility) hear each other. A LiveKit listener with a token but no keys gets noise only.
- The gate passes.
- Commit `feat(core): exchange call keys with Matrix 2.0 members`, `Step: rtc2.5`.
Evidence: `CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4` passes (encrypted mixed-mode audio).

### Task 6: Sticky ringing and the `rtc.slot`
Language: rust
Files: crates/core/src/call/ringing.rs, crates/core/src/call/watcher.rs, crates/core/src/call/mod.rs, crates/core/tests/call_ringing.rs, PROGRESS.md
Depends on: Task 5 (uses the Matrix2 setting from Task 4)
Goal: rings work with Matrix 2.0 clients, and a closed slot is honoured as js-sdk does.
Acceptance criteria:
- **Sending notifications:** `send_notification` sends `org.matrix.msc4075.rtc.notification` with `.with_sticky_duration(lifetime + 20 s)` when `supports_sticky_events()` is true, and as today otherwise. The content is unchanged. It references our membership event, whether sticky or state.
- **Declines:** `DeclineCall` sends the decline as a regular event, unchanged (D7).
- **Receiving:**
  - `CallWatch` also handles notifications from the live sticky map (on the 2 s recheck, and after `Lagged`). The existing `handled` set prevents double rings.
  - A notification for a call whose members are all sticky rings, and stops as today: answered, declined, ended, expired.
  - A sticky decline keyed by our ring's event ID, from us on another device, stops our ring.
  - A sticky decline keyed by the notification we sent, from the callee, gives `CallDeclined`.
- **Slot:**
  - A closed slot (`status` not `open`, or `application.type` not `m.call`) stops rings, as today, and hides sticky members (Task 3). With no slot, both count.
  - Twicecat never sends `rtc.slot`, matching EC v0.30.1.
  - The module doc and the ringing deviation note in PROGRESS.md are updated.
- **Unit tests:** the slot rule cases; a sticky decline matched by its key.
- **Integration tests** (`call_ringing.rs`, new ignored cases):
  - a DM call from alice in Matrix2 mode rings carol, and the notification carol receives carries `msc4354_sticky`;
  - carol answering stops the ring;
  - carol declining stops it, and alice gets `CallDeclined`;
  - the existing ringing cases still pass.
- The gate passes.
- Commit `feat(core): ring with sticky call notifications and honour the rtc slot`, `Step: rtc2.6`.
Evidence: `CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_ringing -- --ignored --test-threads=4` passes against the local stack.

### Task 7: Automatic mode, and what the app is told
Language: rust
Files: crates/core/src/api/mod.rs (`RtcMode`, `CoreEvent::CallModeSupport`, `CoreEvent::CallMode`), crates/core/src/call/mod.rs, crates/core/src/call/membership.rs, crates/core/src/engine/mod.rs, crates/core/src/bin/twicecat-cli (ignore the new events, if its match needs it), crates/app/src/state.rs (ignore the new events until Task 8), crates/core/tests/call_sticky.rs, PROGRESS.md
Depends on: Task 6
Goal: `Automatic` picks Matrix 2.0 or Compatibility by the D4 rule, and the core tells the app whether Matrix 2.0 is available and which mode each call uses.
Acceptance criteria:
- **The rule:** a pure `choose_mode(choice, server_supports_sticky, &active_others) -> RtcMode` implements D4. It is unit-tested on every case:
  - `Compatibility` → Compatibility;
  - `Matrix2` → Matrix 2.0, but Compatibility without server support;
  - `Automatic` with an empty call → Compatibility;
  - `Automatic` with all others sticky → Matrix 2.0;
  - `Automatic` with any state member → Compatibility;
  - `Automatic` without server support → Compatibility.
- **Join:** `CallSession::join` calls it once, before scheduling the delayed leave, with the `rtc_mode` in effect at join time. The mode is kept for the whole join, rejoins included. It is logged at info, without IDs.
- **`CoreEvent::CallModeSupport { matrix2_available }`** is emitted once per logged-in session after sync starts, from `supports_sticky_events()`. A failed check counts as `false` and is retried at the next join. Engine unit test on the pure emission helper.
- **`CoreEvent::CallMode { room_id, mode }`** is emitted after a join has chosen, before `CallState::Connected`.
- `scripts/check-core-api.sh` passes: the new types are plain core types.
- **Integration tests** (`call_sticky.rs`, alice with `Automatic`):
  - carol, a plain client, holds a sticky membership → alice joins with a sticky membership and gets `CallMode { mode: Matrix2 }`;
  - with carol's state membership instead → a state membership and `Compatibility`;
  - in an empty room → a state membership;
  - alice gets `CallModeSupport { matrix2_available: true }` after login.
- The gate passes.
- Commit `feat(core): choose the MatrixRTC mode automatically and report it`, `Step: rtc2.7`.
Evidence: `CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4` passes against the local stack.

### Task 8: "Call mode" page in the call settings (app)
Language: rust
Files: crates/app/src/audio_settings.rs (`AudioPage::CallMode`, `AudioMessage::RtcMode`, handling of the new events), crates/app/src/screens/audio_settings.rs (the page), crates/app/src/calls.rs or crates/app/src/state.rs (stores `matrix2_available` and the current call's mode), crates/app/tests/ui_gallery.rs and crates/app/tests/common/fixture.rs (new shot `audio-call-mode`), PROGRESS.md
Depends on: Task 7
Goal: the user picks the MatrixRTC mode in the call settings card (D5), and sees which mode the current call uses.
Acceptance criteria:
- **The page:**
  - `AudioPage::CallMode`, labelled "Call mode", sits in `AudioPage::ALL` after `Announce` and before `Diagnostics`. Its `sends()` lists `RtcMode`.
  - The page offers three choices: "Automatic (recommended)", "Compatibility", "Matrix 2.0". Each has a one-line note on who sees whom: Compatibility works with every Element Call; Matrix 2.0 needs Element Call 0.30 or later and a homeserver with sticky events.
  - "Matrix 2.0" is disabled, with the note "Your homeserver does not support it", unless the last `CallModeSupport` said `matrix2_available`. A stored `Matrix2` on such a server stays shown as selected, with that note.
  - A line reads "This call uses: Compatibility / Matrix 2.0" while in a call (from `CoreEvent::CallMode`), else "Applies to the next call".
- **Saving:** choosing sends `Command::UpdateAudioSettings` with only `rtc_mode` changed, through the existing settings path. The UI follows the echoed `CoreEvent::AudioSettings`, as the other pages do.
- **App unit tests** (no rendering):
  - the message builds the right command with the other fields untouched;
  - `CallModeSupport` gates whether Matrix 2.0 can be chosen (a `RtcMode(Matrix2)` message while unavailable sends nothing);
  - `CallMode` sets the line, and `CallState` `Left` clears it;
  - `AudioPage::ALL` and `index()` include the new page;
  - the existing page-message consistency test covers it.
- **Gallery:** the shot `audio-call-mode` is added, and the gallery test builds it.
- `scripts/check-app-deps.sh` passes: no SDK dependency in `crates/app`.
- **Human checkpoint**, added to PROGRESS.md and not ticked by the agent (rule 9):
  - the page renders in light and dark themes;
  - the disabled state and its note read well;
  - the call bar's settings button reaches the page during a call;
  - the "This call uses" line is right in a Matrix 2.0 and in a Compatibility call;
  - the choice survives a restart.
- The gate passes.
- Commit `feat(app): choose the MatrixRTC mode in the call settings`, `Step: rtc2.8`.
Evidence: `CARGO_BUILD_JOBS=4 cargo test -p twicecat-app -- --test-threads=4` passes (unit and gallery tests). The rendering is **HUMAN**: open the Voice & audio card from the call bar's settings button, then "Call mode".

### Task 9: Element Call Matrix 2.0 interop, docs, human checkpoint
Language: rust
Files: crates/core/tests/call_sticky.rs, crates/core/tests/fixtures/, docs/plans/phase6-calls.md, README.md (the call interop line, if present), PROGRESS.md
Depends on: Task 8
Goal: show the result holds against what Element Call actually sends, and hand the browser checks to the human.
Acceptance criteria:
- **Simulated Element Call member** (automated). A test plays an EC v0.30.1 member:
  - a plain client sends the js-sdk fixture join, with its service URL set to `lk-jwt-b`;
  - a LiveKit participant publishes a tone there as `carol:DEVICE`.

  Then:
  - alice (`Automatic`) joins in Matrix 2.0 mode, hears the tone and gets carol in `CallParticipants`;
  - carol's plain client reads alice's sticky membership and validates it with a test-side port of js-sdk `checkRtcMembershipData`;
  - in an encrypted room, with carol's key sent as `m.rtc.encryption_key` by the test, alice still hears carol.
- **Human checkpoint** (PROGRESS.md, not ticked by the agent). Against the local stack, with Element Call in Matrix 2.0 mode (`docker compose --profile element up -d`, or a call.element.io build pointed at the stack), in plain and encrypted rooms:
  - Twicecat and EC see and hear each other;
  - a ring from each side rings the other;
  - a Twicecat crash removes it from EC within about 20 s;
  - in a mixed room (EC Compatibility + EC Matrix 2.0 + Twicecat), Twicecat lists everyone;
  - each Twicecat "Call mode" choice behaves as its note says.

  The EC version used is recorded. If the bundled Element Web v1.12.33 embeds an EC without Matrix 2.0, or with an older format, the human is asked before any image change (rule 3).
- **Docs:**
  - `phase6-calls.md` decision 10 is marked "done by `matrix2-rtc-mode`", with a pointer.
  - PROGRESS.md gets the section summary: steps, checks run, and open issues. The open issues are:
    - D3 `url`-only transports; the follow-up issue is filed with `gh issue create` and its number recorded;
    - D8, the encrypted delayed leave;
    - the SDK's `update_delayed_event`, which could later replace `update_delayed_leave`.
- The gate passes. `call_sticky`, `call_signalling`, `call_ringing` and `call_media` pass on the local stack.
- Commit `feat(core): test Matrix 2.0 interop against Element Call's format`, `Step: rtc2.9`.
Evidence: `CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test call_sticky -- --ignored --test-threads=4` passes (the simulated EC member). The browser interop is **HUMAN** (the checkpoint list in PROGRESS.md).

## For approval with this plan
- **API additions** (the human approves the core API):
  - `RtcModeChoice` and `AudioSettings.rtc_mode` (Task 4);
  - `RtcMode`, `CoreEvent::CallModeSupport { matrix2_available }` and `CoreEvent::CallMode { room_id, mode }` (Task 7).
- **The setting's place:** a new "Call mode" page in the Voice & audio card (D5).
- **Provisional decisions** D1, D3, D7, D8 and D9, taken from the earlier questions.

PLAN READY — awaiting validation
