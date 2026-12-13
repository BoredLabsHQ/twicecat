# Clear Notifications On Read Plan
Status: APPROVED

## Goal
Fix BoredLabsHQ/twicecat#93, "fix(app): notifications persist after the channel is read". When a room is read, the desktop notifications already shown for it close, and the app forgets the room's notification state, so the next message makes a new notification instead of folding into one that is gone. "Read" means either of these:
- this device sends the room's read receipt;
- the room's unread notification and mention counts drop to zero, for example because it was read on another device.

The unread badges and tray totals already clear. This fix is about the OS notification and the app's per-room notification state.

The work goes on the existing branch `feat/clear-notifications-on-read` as three commits, one per task:
- Task 1 covers Linux and the app-side state: `fix(app): …`, trailer `Step: issue-93.1`.
- Task 2 bumps the direct `windows` dependency to `=0.101.0` and ports the existing Windows call sites: `fix(deps): …`, trailer `Step: issue-93.2`.
- Task 3 covers Windows toasts, on the 0.101.0 APIs: `fix(app): …`, trailer `Step: issue-93.3`.

This plan is committed first as `docs(plan): …` once approved. macOS stays out of scope (see "Known limits").

### Root cause (surveyed at `3ff825f`)
- **Nothing ever closes a shown notification.** `crates/app/src/notifications.rs` has a `Notifier` trait with only `show`.
  - On Linux, `SystemNotifier::show` starts a thread that runs `deliver` (`notifications.rs:328`). `deliver` calls `Notification::show()`, sends `Message::NotificationShown { room_id, id }`, and then blocks in `handle.wait_for_action(...)`. That call consumes the handle, so nothing else can close the notification.
  - When more than `MAX_WAITING` (16) notifications are already waiting, the handle is dropped at once instead.
  - On Windows and macOS (`notifications.rs:368`), `deliver` shows title and body through notify-rust and drops the handle straight away.
    - It never sends `NotificationShown`, so on Windows `Folding` never learns an ID. A burst shows one toast per fold step, each saying "N new messages", instead of replacing one toast.
    - A click does what the OS does by default (plan Q10).
- **The app does not act when a room is read.**
  - `App::read_receipt` (`state.rs:2875`) sends `Command::MarkRead` and does nothing else.
  - `CoreEvent::RoomListChanged` (`state.rs:1681`) applies the new unread counts and does nothing else.
  - `Message::NotificationShown` (`state.rs:1262`) only feeds `Folding::shown`.
  - Because of this, the room's `Folding` entry also outlives the read. A message within `FOLD_WINDOW` after the read folds into the closed notification and says "N new messages".
- **The core is not at fault.**
  - `Command::MarkRead` sends an `m.read` receipt (`engine/mod.rs:895`), and the SDK's client-side counts drop, so the room badge and `UnreadTotals` clear.
  - The ignored local-stack test `unread_totals_follow_a_message_and_mark_read` in `crates/core/tests/notifications.rs:505` already covers this.
  - No core or API change is needed.

### Verified APIs (AGENTS.md rule 2)
**notify-rust `=4.19.0`**, default features `z` (zbus + async). The files are in `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/notify-rust-4.19.0/`.
- `src/xdg/mod.rs`:
  - `NotificationHandle::id(&self) -> u32` (:320);
  - `#[cfg(feature = "zbus")] pub async fn wait_for_action_async<F: FnOnce(&NotificationResponse)>(&self, F)` (:177);
  - `#[cfg(feature = "zbus")] pub async fn close_async(&self)` (:224), which sends D-Bus `CloseNotification(id)` (`src/xdg/zbus_rs/handle.rs:36-50`).
- `NotificationResponse::{Default, Action(String), Reply(String), Closed(CloseReason)}` is in `src/response.rs:64`. The zbus signal loop maps the `"default"` action key to `NotificationResponse::Default` (`src/xdg/zbus_rs.rs:150-156`).
- The pinned notify-rust has **no public close-by-ID**: `zbus_rs` and `handle_action` are not re-exported. So a notification can only be closed through its own handle, and the thread that holds the handle has to do it.
- **The Windows backend cannot close or tag.**
  - The Windows `NotificationHandle` (`src/windows.rs:104-140`) has no `close`.
  - `show_notification` (`src/windows.rs:14-47`) builds a `tauri_winrt_notification::Toast` that has no tag or group.
  - tauri-winrt-notification 0.8.1 sets a tag only on progress toasts (`src/lib.rs:764-765`), and its `show()` returns `Result<()>` (`src/lib.rs:751`).
  - So Windows has to show its toasts itself (Task 3).
- **What a Windows toast looks like today.** Task 3 reproduces it.
  - The app sets no `app_id`, so the AUMID is `Toast::POWERSHELL_APP_ID` = `{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe` (`notify-rust src/windows.rs:76-79`; `tauri-winrt-notification-0.8.1/src/lib.rs:328-329`).
  - The template is `ToastGeneric` with `<text id="1">` for the title, an empty `<text id="2">` for the subtitle, and `<text id="3">` for the body. `duration="short"` comes from `Timeout::Default`. There is `<audio silent="true"/>`, because no sound is set. See `tauri-winrt-notification src/lib.rs:553-690` and `notify-rust src/windows.rs:49-89`.
  - tauri sets the text with `SetInnerText` (`lib.rs:616`). Our body is already escaped for markup (`escape_markup`), so today a `&` in a message shows as the literal text `&amp;` on Windows. Task 3 fixes this as a side effect.
- **The executor** comes from the futures crate, re-exported by iced, with no new dependency:
  - `iced::futures::executor::block_on` (futures `executor` feature, enabled through iced's `thread-pool`; already used in `crates/app/src/blocking.rs`);
  - `iced::futures::future::select`;
  - `iced::futures::channel::oneshot`.
- **`windows` 0.101.0** (the target of Task 2) is in `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/windows-0.101.0/` (fetched with `cargo info windows@0.101.0`; latest on crates.io; MIT OR Apache-2.0; `rust-version = "1.85"`, the toolchain is 1.97.1). Its `src/lib.rs:16` is `pub use windows_core as core;`, so `windows::core::{HSTRING, HRESULT, PCWSTR, Result}` keep their paths.
  - Toast APIs, `src/Windows/UI/Notifications/mod.rs`:
    - `ToastNotification` (:2627); `SetTag(&self, &HSTRING) -> Result<()>` (:2685), `Tag() -> Result<HSTRING>` (:2689), `SetGroup(&self, &HSTRING) -> Result<()>` (:2696), `Group() -> Result<HSTRING>` (:2700);
    - `ToastNotification::CreateToastNotification<P0: Param<XmlDocument>>(content) -> Result<Self>` (:2777, behind `#[cfg(feature = "Data_Xml_Dom")]` at :2776);
    - `ToastNotificationHistory::RemoveGroupedTagWithId(&self, tag: &HSTRING, group: &HSTRING, applicationid: &HSTRING) -> Result<()>` (:2846);
    - `ToastNotificationManager::CreateToastNotifierWithId(&HSTRING) -> Result<ToastNotifier>` (:2925) and `ToastNotificationManager::History() -> Result<ToastNotificationHistory>` (:2938);
    - `ToastNotifier::Show<P0: Param<ToastNotification>>(&self, P0) -> Result<()>` (:3110). The same generic shape as 0.62.2 (:3383), so `.Show(&toast)` works.
  - `src/Windows/Data/Xml/Dom/mod.rs`: `XmlDocument` (:3101), `XmlDocument::new() -> Result<Self>` (:3105) and `LoadXml(&self, &HSTRING) -> Result<()>` (:3223).
  - Features in its `Cargo.toml`: `UI_Notifications = ["UI"]` (:330), `Data_Xml_Dom = ["Data_Xml"]` (:102).
  - **Probe (architect, Linux, `x86_64-pc-windows-gnu`):** a throwaway crate in the scratchpad with `windows =0.101.0` and features `Win32_System_Console`, `UI_Notifications`, `Data_Xml_Dom` compiles every call above (`XmlDocument::new`, `LoadXml`, `CreateToastNotification(&doc)`, `SetTag`/`SetGroup`/`Tag`/`Group`, `CreateToastNotifierWithId(..)?.Show(&toast)`, `History()?.RemoveGroupedTagWithId(..)`) plus `main.rs`'s console code, clippy `-D warnings` clean. That proves the signatures, not runtime behaviour.
- **Existing call sites of `windows` 0.62.2 and what changes in 0.101.0** (`crates/ptt` uses `windows-sys =0.61.2`, not `windows`; it is not touched):
  - `crates/app/src/main.rs:213` `attach_parent_console`: `AttachConsole` (0.101.0 `src/Windows/Win32/System/Console/mod.rs:27`), `GetStdHandle` (:327), `ATTACH_PARENT_PROCESS` (:594), `STD_OUTPUT_HANDLE` (:1001). Same signatures; no source change (probe above).
  - `crates/audio/src/wasapi/mod.rs` and `stream.rs` (MMDevice enumerator, `#[implement(IMMNotificationClient)]` via `windows_core::implement`, `IAudioClient2`, events, `HSTRING`), and `crates/audio/examples/dfn_profile.rs:81` (`FILETIME`, `GetProcessTimes`).
  - **One break, found by `cargo check -p twicecat-audio --target x86_64-pc-windows-gnu --all-targets` on a scratch copy with the bump:** `IMMDevice::Activate` (`stream.rs:200`) is not found. In both versions it is gated on `Win32_System_Com_StructuredStorage` and `Win32_System_Variant` (0.62.2 `Media/Audio/mod.rs:5375`; 0.101.0 :5598, which adds `Win32_Foundation`). twicecat-audio never asked for those two features: it got them through feature unification with cpal 0.18.2, whose `windows 0.62.2` dependency enables them (`cpal-0.18.2/Cargo.toml:301`, `:306`). On a separate 0.101.0 copy nobody else enables them. **Fix: add `"Win32_System_Com_StructuredStorage"` and `"Win32_System_Variant"` to twicecat-audio's `windows` features** (0.101.0 `Cargo.toml:572`, `:656`). With that, `cargo check` and `cargo clippy -p twicecat-audio --target x86_64-pc-windows-gnu --all-targets -- -D warnings` pass with **no source change** in crates/audio.
  - **`windows-core`:** twicecat-audio also pins `windows-core = "=0.62.2"` directly, because `#[implement]` expands to `::windows_core::…` paths (`windows-implement-0.101.0/src/gen.rs:44,61,66`), which a `use` alias cannot satisfy. It must move to `=0.101.0` together with `windows` (see Q3).
  - twicecat-app cannot be compiled for Windows on Linux (`webrtc-sys` build script fails), so its Windows code is gated on Windows (below).

  The implementer re-confirms each API with the registry source, or with `cargo doc` on Windows, before using it, and cites file:line in PROGRESS.md.

### Dependency decision for Windows (rule 3)
**Approved by the user:** the direct `windows` dependency goes from `=0.62.2` to `=0.101.0`. No other pin changes: notify-rust stays `=4.19.0` (already the latest), cpal `=0.18.2`, gilrs, tray-icon and `windows-sys =0.61.2` (ptt) stay.
- **Where:** both crates that depend on `windows` directly:
  - `crates/app/Cargo.toml` `[target.'cfg(windows)'.dependencies]`: `windows = { version = "=0.101.0", features = ["Win32_System_Console"] }` (Task 2), then `+ "UI_Notifications", "Data_Xml_Dom"` (Task 3).
  - `crates/audio/Cargo.toml` `[target.'cfg(target_os = "windows")'.dependencies]`: `windows =0.101.0` with today's features plus `Win32_System_Com_StructuredStorage` and `Win32_System_Variant`, and `windows-core = "=0.101.0"` (Q3).
  - The comments on both lines that say "the version cpal already uses" are rewritten: the crates now use their own copy, and why (Task 2).
- **Two copies of `windows` on Windows builds.** cpal 0.18.2, gilrs-core 0.6.8 and tauri-winrt-notification 0.8.1 (via notify-rust) keep `windows 0.62.2` (`cargo tree --target x86_64-pc-windows-gnu -i windows@0.62.2`). No type crosses between the copies: twicecat-audio only hands cpal strings (device IDs), and Task 3 never touches notify-rust's toast types. The cost is compile time on Windows; Linux and macOS do not build either copy (target-gated).
- **`Cargo.lock` changes in Task 2** (measured on a scratch copy): it gains `windows`, `windows-collections`, `windows-core`, `windows-future`, `windows-implement`, `windows-interface`, `windows-link`, `windows-numerics`, `windows-reference`, `windows-result`, `windows-strings`, `windows-threading` and `windows-time`, all `0.101.0`, all `MIT OR Apache-2.0`, all from crates.io. Nothing is removed (0.62.2 and 0.58.0 stay for the transitive users). Task 3 only adds features, so the lock does not change again.
  - **Side effect, measured with a structural compare of the two lock files (`cargo update -w` and a plain `cargo metadata` give the same result):** re-resolving also re-points some existing dependency edges to *higher versions already in the lock*; no package version is added or removed by this. `arboard`, `dirs-sys`, `errno`, `nu-ansi-term`, `quinn-udp`, `rustix`, `rustls-platform-verifier` and `tempfile` move from `windows-sys 0.59.0` to `0.61.2`, `winapi-util` from `windows-sys 0.48.0` to `0.61.2` (all Windows-only edges), and `tempfile` from `getrandom 0.3.4` to `0.4.3` (this one also applies on Linux and macOS). Each is inside the crate's declared range (for example `arboard-3.7.0` asks `windows-sys >=0.52.0, <0.62.0`). It is not a pin change, so it does not need rule 3 approval, but it is listed for the user (Q4) and checked exactly in Task 2.
- **cargo-deny** (pinned 0.20.2 via `scripts/fetch-cargo-deny.sh`), run on that scratch copy: `advisories ok, bans ok, licenses ok, sources ok`, exit 0. `deny.toml` has `[bans] multiple-versions = "warn"` and no `skip` list, so the new duplicates only add warnings (71 → 76 duplicate warnings). **No `deny.toml` change**; no skip entries are added.
- **Licences / notices:** `about.toml` accepts MIT and Apache-2.0, so `scripts/third-party-notices.sh --target x86_64-pc-windows-msvc` (release Windows job) accepts the new crates. cargo-about is not installed here; the release workflow's Windows job is where it runs.
- **Flatpak:** `packaging/flatpak/cargo-sources.json` is generated from `Cargo.lock`, and CI's `scripts/flatpak.sh check` fails until it matches, so Task 2 regenerates it with `scripts/flatpak.sh sources` in the same commit.
- **Dependabot:** `windows` and `windows-core` are already in the cargo group's exclude list (`.github/dependabot.yml:80-81`), so future bumps still come one crate per pull request. No change.

### Decisions: shared and Linux (Task 1)
- **Closing on Linux: each waiting thread selects between the action and a close request.**
  - In `deliver`, after the notification is shown and a `WAITING` slot is taken, the thread registers a `oneshot::Sender<()>` for the OS ID in a shared `Closers` registry. Only then does it send `NotificationShown`, so by the time the app knows the ID, the notification can be closed.
  - The thread then runs `block_on(select(handle.wait_for_action_async(..), close_rx))`:
    - **Action first:** as today. `Default`, or `Action("default")`, sends `OpenRoomFromNotification`.
    - **Close request (`Ok(())`):** it keeps the wait future alive but unpolled (bound as `_wait`, dropped at the end of the block) and calls `handle.close_async().await`.
    - **Sender dropped (`Err(Canceled)`):** it stops waiting and does not close.
  - Either way the thread then calls `Closers::finish(id, generation)` and frees its `WAITING` slot.
- **`Closers` registry (pure, unit-tested, `notifications.rs`).** It is an `Arc<Mutex<…>>` map from OS ID to `(generation, Sender)`, held by `SystemNotifier` on Linux:
  - `register(id) -> (generation, Receiver)`. A second registration for the same ID replaces the first, because a fold that replaces a notification reuses its ID. Dropping the old sender ends the old thread's wait without closing, so one notification no longer has two threads waiting on it, each able to open the room;
  - `close(&[u32])` takes and fires the senders for those IDs;
  - `finish(id, generation)` removes the entry only if it is still that thread's.

  The map never holds more than `MAX_WAITING` entries, because only threads that took a slot register. `Closers`, and the `SystemNotifier` field that holds it, are compiled only for Linux and for tests (`cfg(any(all(unix, not(target_os = "macos")), test))` or equivalent), so Windows and macOS clippy has no dead code.
- **The `Notifier` trait gets `fn dismiss(&self, ids: &[u32])`.** It does not block. On Linux it only fires the oneshots, and the D-Bus call runs on the waiting threads.
  - `NoNotifier` does nothing.
  - In Task 1, `SystemNotifier::dismiss` does nothing on Windows and macOS.
  - `RecordingNotifier` records the IDs in a new `dismissed: Arc<Mutex<Vec<u32>>>`.
  - `SystemNotifier` stops being a unit struct. It is built with `SystemNotifier::default()` at `state.rs:773`.
- **Which notifications belong to a room: the `Shown` tracker** (pure, `notifications.rs`). It maps `RoomId` to the OS IDs shown for that room:
  - it is fed from `Message::NotificationShown`, next to `Folding::shown`;
  - `take(room) -> Vec<u32>` returns them and forgets them;
  - `take_all()` does the same for every room;
  - `clear()` forgets everything without returning anything.

  It is bounded like `Folding`: at most `MAX_FOLDED_ROOMS` rooms and a few IDs each. When it is full, the oldest room is evicted, and that room's notification is simply not dismissed. Duplicate IDs are not stored twice. The tracker is the same on every platform, so Task 3 only has to start sending `NotificationShown` on Windows.
- **`Folding::forget(room)`** drops the room's fold, so the first message after a read is a new notification (`Delivery::New`, no `replace`).
- **When the app dismisses.** One private helper, `App::dismiss_room_notifications(&RoomId)`, runs `shown.take` → `notifier.dismiss` and `folding.forget`. The app dismisses in three cases:
  1. **This device reads the room.** In `read_receipt`, on `ReadStep::Send`, for the selected room, alongside `Command::MarkRead`.
  2. **The room is read elsewhere, or the read reached the server.** This is Q2, resolved as yes.
     - In `CoreEvent::RoomListChanged`, the app looks at every room that has tracked notifications and is in `self.rooms` both before and after the diffs.
     - It dismisses when `unread_notifications + unread_mentions` was greater than 0 before and is 0 after.
     - A room that is only *missing* after the diffs is skipped, because a search, tab or space filter hides rooms without reading them.
     - Dismissing only on a drop from >0 to 0 avoids closing a fresh notification whose `Notification` event arrived before the list update that raises the count.
  3. **Logout or session expiry** (`back_to_login`).
     - Every tracked notification is dismissed (`take_all`), and `Folding` and the tracker are cleared. This follows the rule already stated there: "Nothing of the old account outlives it".
     - `CoreEvent::LoggedIn` also clears the tracker, next to `folding.clear()`.
- **Incoming-call notifications** go through `App::notify` and `NotificationShown` too, so a read of the call's room also closes its call notification. That is accepted: the room is open, and the call card is in it.
- **Logging.** Nothing new is logged. Notification IDs, room IDs and text are never logged (rule 6).

### Decisions: the `windows` bump (Task 2)
- **One commit, `fix(deps): bump windows to 0.101.0`.** On a feature branch only `feat`, `fix` and `docs` are allowed (rule 5, `scripts/check-commits.sh:33`). A dependency bump is `fix(deps)` in this repo, as every Dependabot and advisory bump on `main` is (`.github/dependabot.yml` header; `3ff825f`, `88f2c7c`). It is its own commit, not folded into Task 3, because it changes two crates and the lock, and it has its own Windows checks (audio, console) that must be told apart from toast failures.
- **Version and features only; no Rust source change is expected.** The scratch build above showed that the only break is the two features twicecat-audio used to get from cpal. If the Windows gate finds another break in `crates/audio` or `crates/app/src/main.rs`, the implementer ports it in this commit with the 0.101.0 API cited; a break outside those files is a rule 8 stop.
- **Nothing else moves:** `cargo update` is not run broadly (no `cargo update` without `-w`, no `-p` on third-party crates). The lock change comes from `cargo metadata`/`cargo check` resolving the edited manifests. The implementer checks that only the 13 `windows*` 0.101.0 packages are added, nothing is removed, no package changes version, and the only re-pointed edges are the nine listed under "Dependency decision". Hand-editing the lock to keep the old edges is not done (cargo would rewrite it on the next resolve).
- **Comments:** the `windows`/`windows-core` comments in both manifests stop claiming "the version cpal already uses" and say instead that these are the crates' own copy at 0.101.0 (cpal, gilrs and tauri-winrt-notification keep 0.62.2), and that `Win32_System_Com_StructuredStorage`/`Win32_System_Variant` are for `IMMDevice::Activate`.

### Decisions: Windows toasts (Task 3)
- **Show toasts through WinRT, without notify-rust, in a `#[cfg(windows)]` `deliver`.** macOS keeps today's notify-rust show-only path in a `#[cfg(target_os = "macos")]` `deliver`.
  - **ID:** `replace` (the fold's toast) or the next value of a process-wide `AtomicU32` counter that never yields 0.
  - **Steps:**
    1. `XmlDocument::new()`;
    2. `LoadXml(&HSTRING::from(toast_xml(&title, &body)))`;
    3. `ToastNotification::CreateToastNotification(&doc)`;
    4. `SetTag(&HSTRING::from(id.to_string()))` and `SetGroup(&HSTRING::from(GROUP))`;
    5. `ToastNotificationManager::CreateToastNotifierWithId(AUMID)?.Show(&toast)`.
  - **On success** it sends `Message::NotificationShown { room_id, id }`. So `Folding` learns the ID, and the next fold step reuses the same tag and group, which replaces the toast instead of stacking a new one. `Shown` learns the ID too, for dismissal.
  - **On any error** it returns silently, as today: there is no service, or the system refused.
- **AUMID:** a `WINDOWS_APP_ID` constant equal to the PowerShell AUMID that notify-rust uses today, with a comment that cites its source. The toasts keep their current origin and history.
  - Registering a real AUMID needs a Start-menu shortcut from the installer. That is out of scope and listed under "Known limits".
  - Tag and group are 64 characters at most. That is why the tag is the numeric ID and the group is the constant `twicecat`, never a room ID.
- **`toast_xml(title, escaped_body) -> String` (pure, unit-tested on Linux).** It is compiled under `cfg(any(windows, test))`.
  - It produces exactly today's toast: `<toast duration="short"><visual><binding template="ToastGeneric"><text id="1">{title}</text><text id="2"></text><text id="3">{body}</text></binding></visual><audio silent="true"/></toast>`.
  - The title is escaped with `escape_markup`.
  - The body is used as it is. It is already `escape_markup` output, which is valid XML character data, so the XML parser decodes it and `&` shows as `&`.
  - Characters that XML 1.0 does not allow (U+0000–U+0008, U+000B, U+000C, U+000E–U+001F, U+FFFE, U+FFFF) are dropped from both, so `LoadXml` cannot fail on message text.
  - Message text never reaches an attribute.
- **Same behaviour as today, apart from the fixes:**
  - title and body, PowerShell origin, short duration, silent, no buttons, no icon;
  - a click still does what the OS does by default. Click-to-open on Windows would need an `Activated` handler on a toast object that stays alive, or a registered COM activator. It is not in this fix. It is listed under "Known limits".
  - What changes: toasts can be closed, a burst replaces one toast, and `&`, `<` and `>` show correctly.
- **`SystemNotifier::dismiss` on Windows** starts one short-lived thread named "notification". The thread calls `ToastNotificationManager::History()?.RemoveGroupedTagWithId(&HSTRING::from(id.to_string()), &HSTRING::from(GROUP), AUMID)` for each ID and ignores errors. The UI thread never waits on WinRT. If the thread cannot start, nothing is dismissed. This removes the toast from the screen and from the action centre.
- **Logging:** none, as in Task 1.

### Known limits (rustdoc on `Notifier::dismiss` and `SystemNotifier`, and in PROGRESS.md)
- **All platforms:**
  - a tracked room that is not in `self.rooms` when it is read (hidden by the search, tab or space filter, or not loaded yet) is not dismissed;
  - a `NotificationShown` that arrives just after this device's read-receipt dismiss is not closed;
  - an ID evicted from `Shown` (`MAX_FOLDED_ROOMS` = 64 rooms or `MAX_IDS_PER_ROOM` = 4 IDs) is not dismissed, on Linux as well as Windows.
- **Linux:** a notification shown while 16 others are already waiting cannot be closed. It stays until the notification server expires it or the user dismisses it.
- **Windows:**
  - the toasts still come from the PowerShell AUMID, as today;
  - a click does not open the room;
  - an ID evicted from `Shown` when it is full is not dismissed.
- **macOS:** notifications are not closed by the app. Closing them needs notify-rust's `preview-macos-un` feature (`UNUserNotificationCenter`), which only works in a signed app bundle. That is a dependency-feature change and a packaging change, so it is a follow-up issue.

### Rules (AGENTS.md)
- **Rule 2:** only the APIs listed above. Each one is confirmed against the pinned source and cited in PROGRESS.md.
- **Rule 3:**
  - Task 1 changes no versions and adds no crates or features.
  - Task 2 changes `windows` `=0.62.2` → `=0.101.0` in crates/app and crates/audio (approved by the user), `windows-core` `=0.62.2` → `=0.101.0` in crates/audio (Q3: must be confirmed before Task 2 starts), and adds `Win32_System_Com_StructuredStorage` and `Win32_System_Variant` to crates/audio's `windows` features. No other pinned version changes.
  - Task 3 adds only the `UI_Notifications` and `Data_Xml_Dom` features to crates/app's `windows =0.101.0` line.
  - `Cargo.lock`: unchanged by Task 1 and Task 3; Task 2 adds exactly the 13 `windows*` 0.101.0 packages listed above, removes none, and re-points only the listed edges.
- **Rule 7:** crates/app uses only `twicecat_core::api`. `scripts/check-app-deps.sh` and `scripts/check-core-api.sh` pass. There is no core API change, and `git diff main -- crates/core` is empty. Task 2 touches `crates/audio/Cargo.toml` only (manifest; no audio API change).
- **Rule 5:**
  - Each task is one commit, with `Fixes #93` in the body of the Task 3 commit (the last one).
  - Follow-ups are folded in with `--fixup` and `rebase --autosquash`.
  - `PROGRESS.md` gets a section "Notifications cleared on read (#93; branch feat/clear-notifications-on-read)". It holds all three steps, the checks run, the cited APIs, the dependency change, the known limits, and the human checkpoint. The ledger is `docs/plans/clear-notifications-on-read.progress.md`.
- **Gate, for every task (Linux):**
  - `cargo fmt --all`;
  - `cargo clippy --workspace --all-targets -- -D warnings`, and again with `--all-features`;
  - `cargo test --workspace`;
  - `cargo check --workspace --lib --bins --locked`;
  - `scripts/check-app-deps.sh`, `scripts/check-core-api.sh`, `scripts/check-commits.sh main`;
  - `cargo deny --workspace check`, through `scripts/fetch-cargo-deny.sh` as in CI;
  - `scripts/flatpak.sh check` (it matters from Task 2 on, where the lock changes).
- **Windows gate (Tasks 2 and 3).** Linux cannot compile twicecat-app for Windows (`webrtc-sys`'s build script fails for `x86_64-pc-windows-gnu`). So the Windows code is gated by one of these, and the ledger records which:
  - the user runs, on Windows, `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` and `cargo test --workspace --locked $(scripts/unit-test-targets.sh) -- --skip perf_` (in Git Bash; `-j 6` if linking runs out of commit memory, PROGRESS.md Phase 6 finding);
  - or the CI Windows leg (the same two commands; it runs when the PR is ready for review) is green.

  Task 2 also has a **Linux pre-check that is a real gate**: `cargo clippy -p twicecat-audio --target x86_64-pc-windows-gnu --all-targets --locked -- -D warnings` passes (the `x86_64-pc-windows-gnu` target is installed; the architect ran this on a scratch copy). For twicecat-app, `cargo check -p twicecat-app --target x86_64-pc-windows-gnu` is not available and is not tried.
- **Rule 8:** if a listed WinRT API behaves differently from what is described here, or the Windows build fails for a reason outside the files a task lists, stop and ask.
- **Rule 9:** whether a notification actually closes on a real desktop cannot be checked automatically, nor whether Windows audio and the console still work after the bump. Windows compile results that come only from the user or CI, and all on-device behaviour, go on the human checkpoint list and are not marked done by the implementer.

### Task 1: Close a room's notifications when it is read (Linux and app state)
Language: rust
Files:
- `crates/app/src/notifications.rs`:
  - `Closers` (register, close, finish, with generations; Linux and test only);
  - the `Shown` tracker;
  - `Folding::forget`;
  - `Notifier::dismiss`;
  - `SystemNotifier` holding `Arc<Mutex<Closers>>` on Linux and implementing `dismiss`, which is a no-op elsewhere;
  - the Linux `deliver` using `select(wait_for_action_async, close_rx)` and `close_async`;
  - `NoNotifier::dismiss`, and `RecordingNotifier.dismissed`;
  - rustdoc for the known limits;
  - unit tests.
- `crates/app/src/state.rs`:
  - a `shown_notifications: notifications::Shown` field;
  - `NotificationShown` records into it;
  - `dismiss_room_notifications`;
  - the hooks in `read_receipt`, `RoomListChanged`, `back_to_login` and `LoggedIn`;
  - `SystemNotifier::default()` at :773;
  - tests in the notifications test module (`state.rs` ~8780, where `Rig` gains `dismissed`).
- `PROGRESS.md`; `docs/plans/clear-notifications-on-read.progress.md` (new).

Depends on: none
Review: standard

Acceptance criteria:
- **`Closers` unit tests:**
  - `close(&[id])` makes the registered receiver resolve `Ok(())`;
  - registering the same ID again makes the first receiver resolve `Err(Canceled)` and keeps only the second;
  - `finish(id, old_generation)` after a re-registration leaves the new entry in place;
  - `finish(id, generation)` removes it;
  - `close` of an unknown ID is a no-op.
- **`Shown` unit tests:**
  - `record(room, id)` then `take(room)` returns the IDs once, and a second `take` is empty;
  - IDs of another room are untouched;
  - a duplicate ID is stored once;
  - the tracker never holds more than `MAX_FOLDED_ROOMS` rooms after 3 × `MAX_FOLDED_ROOMS` inserts;
  - `take_all` empties it.
- **`Folding::forget(room)` unit test:** the next `admit` for that room is `Delivery::New` within `FOLD_WINDOW`, and other rooms keep their folds.
- **App test, read here:**
  - with the window unfocused, a notification for room `b` is shown, then `NotificationShown { b, 41 }` arrives;
  - `b` is selected and at the bottom, and the window is focused, so `Command::MarkRead { room_id: b, .. }` is sent;
  - `dismissed` is `[41]`;
  - the next notification for `b` within `FOLD_WINDOW`, with the window unfocused again, is a new request with `replace: None` and no "new messages" count.
- **App test, read elsewhere:**
  - `RoomListChanged` with a `ListDiff::Set` that takes `b`'s `unread_notifications` from 2 to 0 dismisses `[41]`;
  - taking `unread_mentions` from 1 to 0, with the other count at 0, also dismisses.
- **App tests, no dismissal:**
  - a diff raising `b`'s count from 0 to 1;
  - a diff that leaves `b` at 3;
  - a `ListDiff::Clear` or filter change that removes `b` from the list;
  - a `MarkRead` for room `a`.

  In all four, `b`'s `41` is not dismissed.
- **App test, logout:** `CoreEvent::LoggedOut` dismisses every tracked ID (rooms `a` and `b`), and a later `NotificationShown` from the old session is not kept past the next `LoggedIn`.
- The existing notification and call-notification tests in `state.rs` and `calls.rs` still pass unchanged, apart from the `RecordingNotifier` construction.
- **Mutations, each recorded in the ledger and reverted:**
  - removing the `read_receipt` hook fails the read-here test;
  - dismissing on any count of 0, not only on a drop from >0, fails the 0→1 test;
  - treating a room missing after the diffs as read fails the filter test;
  - leaving out `Folding::forget` fails the `replace: None` assertion.
- **Rule 2 citations:** PROGRESS.md cites the notify-rust file:line of `wait_for_action_async`, `close_async` and `NotificationResponse`, and the futures re-exports used.
- **PROGRESS.md** has the section above, with a "Notifications cleared on read human checkpoint" holding these Linux items:
  - On Linux (GNOME and KDE Plasma), with the window unfocused, receive a message in room B, then focus the window, open B and scroll to the bottom: B's notification closes. Try with content on and off.
  - Several messages in B fold into "N new messages". Reading B closes it, and the next message shows a fresh single-message notification.
  - Read B on another client (Element) while this app is in the background: B's notification closes within a sync.
  - With unread notifications in two rooms, reading one closes only that one.
  - Clicking a notification still opens its room. Closing one by hand causes no error, and later notifications still work.
  - Log out with notifications on screen: they close.
  - With more than 16 open notifications, the 17th does not close on read (known limit). Note what the server does.
  - macOS: notifications are not closed by the app (known limit).
- **Gate:** all the gate commands above pass. `git diff main -- crates/core Cargo.lock crates/app/Cargo.toml` is empty.
- **Commit:** one commit, `fix(app): close a room's notifications once it is read`, with `Step: issue-93.1`.

Evidence: `cargo test -p twicecat-app --lib notifications` and `cargo test -p twicecat-app --lib state::tests::notifications` pass the new tests.

### Task 2: Bump the direct `windows` dependency to 0.101.0
Language: rust
Files:
- `crates/app/Cargo.toml`: `windows = { version = "=0.101.0", features = ["Win32_System_Console"] }` under `[target.'cfg(windows)'.dependencies]`; the comment above it rewritten (own copy at 0.101.0; cpal and notify-rust's toast crate keep 0.62.2).
- `crates/audio/Cargo.toml`: `windows = { version = "=0.101.0", features = ["Win32_Foundation", "Win32_Media_Audio", "Win32_Security", "Win32_System_Com", "Win32_System_Com_StructuredStorage", "Win32_System_Threading", "Win32_System_Variant"] }` and `windows-core = "=0.101.0"` (Q3); the comments rewritten, including why the two new features are needed (`IMMDevice::Activate`, no longer unified with cpal's copy).
- `Cargo.lock` (regenerated by cargo from the manifests; no broad `cargo update`).
- `packaging/flatpak/cargo-sources.json` (`scripts/flatpak.sh sources`).
- Only if the Windows gate finds a break the scratch build did not: `crates/audio/src/wasapi/mod.rs`, `crates/audio/src/wasapi/stream.rs`, `crates/audio/examples/dfn_profile.rs`, `crates/app/src/main.rs`.
- `PROGRESS.md`; `docs/plans/clear-notifications-on-read.progress.md`.

Depends on: Task 1 (order only; the two do not share files except PROGRESS.md and the ledger)
Review: security (dependency version change and new crates in the lock)

Acceptance criteria:
- **Manifests:** `grep -rn '"=0.62.2"' crates/*/Cargo.toml` finds nothing; `crates/app/Cargo.toml` and `crates/audio/Cargo.toml` pin `windows` `=0.101.0`, and `crates/audio/Cargo.toml` pins `windows-core` `=0.101.0`. `crates/ptt/Cargo.toml` (`windows-sys =0.61.2`) and every other pin are unchanged: `git diff main -- '*.toml'` touches only those two manifests' `windows`/`windows-core` lines and their comments.
- **Lock:** `git diff main -- Cargo.lock` only adds the 13 packages `windows`, `windows-collections`, `windows-core`, `windows-future`, `windows-implement`, `windows-interface`, `windows-link`, `windows-numerics`, `windows-reference`, `windows-result`, `windows-strings`, `windows-threading`, `windows-time` at `0.101.0`, and points `twicecat-app` and `twicecat-audio` at them. No package is removed and none changes version (`windows 0.62.2` and `0.58.0` stay). The only other dependency-edge changes are the nine listed under "Dependency decision" (`windows-sys` 0.59.0/0.48.0 → 0.61.2 in `arboard`, `dirs-sys`, `errno`, `nu-ansi-term`, `quinn-udp`, `rustix`, `rustls-platform-verifier`, `tempfile`, `winapi-util`; `getrandom` 0.3.4 → 0.4.3 in `tempfile`), checked by a structural compare of `git show main:Cargo.lock` and the new lock (package set plus each package's resolved dependencies) whose output goes in the ledger. Any other difference is a rule 8 stop.
- **Two copies, on purpose:** `cargo tree --target x86_64-pc-windows-gnu -i windows@0.62.2 -e normal` lists only cpal, gilrs-core and tauri-winrt-notification as dependents, and `cargo tree --target x86_64-pc-windows-gnu -i windows@0.101.0 -e normal` lists only twicecat-app and twicecat-audio. Both outputs go in the ledger.
- **Supply chain:** `cargo deny --workspace check` (pinned 0.20.2) prints `advisories ok, bans ok, licenses ok, sources ok`; `deny.toml` is unchanged. The new duplicate-version warnings are noted in the ledger, not suppressed. `scripts/flatpak.sh check` passes with the regenerated `cargo-sources.json`.
- **Windows compile on Linux (audio):** `cargo clippy -p twicecat-audio --target x86_64-pc-windows-gnu --all-targets --locked -- -D warnings` passes. Mutation, recorded in the ledger and reverted: removing `Win32_System_Variant` from crates/audio's features makes it fail with `no method named Activate` at `stream.rs:200`.
- **Linux gate:** all the gate commands above pass. Linux builds no `windows` copy, so this shows only that nothing else moved.
- **Windows gate:** the workspace clippy and unit tests pass on Windows, run by the user or by the CI Windows leg; the ledger records which and the run.
- **Rule 2 citations:** PROGRESS.md cites, in `windows-0.101.0`, every API the existing call sites use that changed location or gating (at least `IMMDevice::Activate` `src/Windows/Win32/Media/Audio/mod.rs:5598` and its cfg; `AttachConsole`/`GetStdHandle`/`ATTACH_PARENT_PROCESS`/`STD_OUTPUT_HANDLE` in `Win32/System/Console/mod.rs`), the feature lines in its `Cargo.toml`, `src/lib.rs:16` (`windows::core` re-export), and `windows-implement-0.101.0/src/gen.rs` for the `::windows_core` paths that keep `windows-core` a direct dependency.
- **PROGRESS.md human checkpoint** gains these Windows 10/11 items, not marked done:
  - `twicecat.exe --help` and `--version` from a terminal still print (console attach).
  - The three ignored device tests pass: `cargo test -p twicecat-audio --lib io::cpal -- --ignored` (`crates/audio/src/io/cpal.rs:875`, `:915`, `:960`).
  - In a call: microphone and speaker work on the default communications devices; unplugging and replugging a headset, and changing the default device in Sound settings, moves the stream (MMDevice notifications through `#[implement]`); the processing thread still reports MMCSS.
- **Commit:** one commit, `fix(deps): bump windows to 0.101.0`, with `Step: issue-93.2`. The body says the bump was approved by the user (rule 3), names the windows-core companion bump and the two added features, and that cpal, gilrs and tauri-winrt-notification keep 0.62.2.

Evidence:
- `cargo clippy -p twicecat-audio --target x86_64-pc-windows-gnu --all-targets --locked -- -D warnings` passes on Linux.
- `cargo deny --workspace check` and `scripts/flatpak.sh check` pass.
- On Windows (user or CI), workspace clippy and unit tests pass.

### Task 3: Show and close Windows toasts through WinRT
Language: rust
Files:
- `crates/app/Cargo.toml`: add `"UI_Notifications"` and `"Data_Xml_Dom"` to the `[target.'cfg(windows)'.dependencies] windows = { version = "=0.101.0", … }` features from Task 2. Update its comment to say what the features are for.
- `crates/app/src/notifications.rs`:
  - `WINDOWS_APP_ID` and the `twicecat` group constant (`GROUP`);
  - `toast_xml` and the non-zero ID counter helper (`cfg(any(windows, test))`);
  - the `#[cfg(windows)]` `deliver` and `dismiss`, on the 0.101.0 APIs listed under "Verified APIs";
  - the `#[cfg(target_os = "macos")]` `deliver`, unchanged in behaviour;
  - rustdoc for the Windows and macOS limits;
  - unit tests, plus `#[cfg(windows)]` tests.
- `PROGRESS.md`; `docs/plans/clear-notifications-on-read.progress.md`.

Depends on: Task 1, Task 2
Review: security (new platform API use with untrusted message text in XML, and a dependency feature change)

Acceptance criteria:
- **`toast_xml` unit tests, which run on Linux:**
  - for a plain title and body, the output equals the exact template above, with `duration="short"`, three `text` elements and `<audio silent="true"/>`;
  - a title with `<b>&"'` comes out as `&lt;b&gt;&amp;"'` inside `<text id="1">`;
  - a body made by `escape_markup("a & <b>")` is embedded unchanged, so it is not escaped twice;
  - XML-illegal characters (`\u{0}`, `\u{8}`, `\u{1F}`, `\u{FFFE}`) are dropped from the title and the body, and tab, LF and CR are kept;
  - a title or body containing `</text><text id="9">` cannot add an element: the output has exactly three `<text` occurrences.
- **ID counter unit test:** the helper never returns 0, including when the counter is at `u32::MAX` and wraps.
- **`#[cfg(windows)]` unit tests** (run in the Windows gate; they show nothing on screen):
  - `XmlDocument::LoadXml` accepts `toast_xml` output for the hostile inputs above;
  - `CreateToastNotification`, `SetTag` and `SetGroup` succeed on it, and `Tag()` and `Group()` read back the ID and `twicecat`.
- **Unchanged parts:**
  - the Linux `deliver` and `dismiss` from Task 1;
  - the macOS `deliver` (notify-rust, title and body, show only);
  - all of Task 1's tests still pass.
- **Mutation, recorded in the ledger and reverted:** removing the title escaping fails the hostile-title test.
- **Rule 2 citations:** PROGRESS.md cites the `windows-0.101.0` file:line of every WinRT API used (the "Verified APIs" list), the feature names in its `Cargo.toml` (`UI_Notifications` :330, `Data_Xml_Dom` :102), and the notify-rust and tauri-winrt-notification lines that set today's toast shape and AUMID.
- **Dependencies:**
  - `git diff <task-2-sha> -- Cargo.lock packaging/flatpak/cargo-sources.json crates/audio` is empty (features are not in the lock);
  - `git diff <task-2-sha> -- crates/app/Cargo.toml` only adds the two features (and the comment);
  - `cargo deny --workspace check` and `scripts/flatpak.sh check` pass.
- **Linux gate:** all the gate commands above pass on Linux.
- **Windows gate:** workspace clippy `-D warnings` (with `--all-features`) and the unit tests, including `cargo test -p twicecat-app --lib notifications`, pass on Windows, run either by the user or by the CI Windows leg. The ledger records which.
- **PROGRESS.md human checkpoint** gains these Windows 10/11 items. They are not marked done:
  - With the window unfocused, receive a message in room B: a toast shows with the same title, body, origin (PowerShell) and silence as before. A message with `&` or `<` shows those characters, not `&amp;`.
  - Several messages in B within the fold window replace one toast that says "N new messages". They do not stack.
  - Focus the window, open B and scroll to the bottom: B's toast leaves the screen and the action centre.
  - Read B on another client while this app is in the background: B's toast is removed within a sync.
  - With toasts in two rooms, reading one removes only that one.
  - Log out with toasts in the action centre: they are removed.
  - Clicking a toast does what it did before (known limit: it does not open the room). Dismissing one by hand causes no error, and later toasts still work.
  - With Focus assist / Do not disturb on, nothing errors.
- **Commit:** one commit, `fix(app): show and close Windows notifications through WinRT`, with `Step: issue-93.3` and `Fixes #93` in the body.

Evidence:
- `cargo test -p twicecat-app --lib notifications` passes on Linux.
- On Windows (run by the user or by CI), the same command passes, including the `cfg(windows)` tests.

## Questions
- **Q1 (resolved): Windows and macOS.**
  - Windows is in scope, as Tasks 2 and 3. The user can test it.
  - macOS stays out, as a documented limit and a follow-up issue. It needs `preview-macos-un` and a signed bundle.
- **Q2 (resolved, yes): read elsewhere.** A read on another device closes the notification here too, when the room's counts drop from >0 to 0 in the room list.
- **Q3 (resolved, yes; the user answered on the plan's approval): `windows-core` in crates/audio.** crates/audio pins `windows-core = "=0.62.2"` as its own direct dependency, because `#[implement(IMMNotificationClient)]` expands to `::windows_core::…` paths. With `windows` at 0.101.0 the implemented interface comes from 0.101.0, so `windows-core` must also be `=0.101.0`: it is the same windows-rs release, and the lock gains it anyway, but it is a second pinned line, so rule 3 asks for an explicit yes.
  - **Answer: yes.** Bump `windows-core` to `=0.101.0` with `windows` in crates/audio (the plan as written).
  - **Alternative (not taken):** keep crates/audio entirely on `windows`/`windows-core` `=0.62.2` (shared with cpal, as its comment says today) and bump only crates/app. Then Task 2 shrinks to crates/app plus the lock, the two extra audio features are not needed, and there is no audio port to check on Windows; but the workspace has two direct `windows` versions.
- **Q4 (resolved, user approval): `windows` version.** The direct `windows` dependency moves from `=0.62.2` to `=0.101.0` (latest on crates.io) in both crates that use it directly, crates/app and crates/audio (crates/ptt uses `windows-sys`, which stays `=0.61.2`). notify-rust stays `=4.19.0`. Transitive users keep 0.62.2, so Windows builds carry two copies; the lock gains 13 `windows*` 0.101.0 crates (Task 2). **For the user's information, not a new approval:** re-resolving the lock also re-points nine existing crates to newer versions already in the lock (`windows-sys` 0.61.2 on Windows; `tempfile` → `getrandom 0.4.3` on every platform); no version is added or removed by that. If you want those edges kept as they are, say so and Task 2 will stop instead.
