# Matrix 2.0 MatrixRTC Mode: PR #92 Review Fixes Plan
Status: APPROVED

## Goal
Address the "changes requested" review by Septimus4 on PR #92 (`feat/matrix2-rtc-mode`): rebase the branch onto `main` without losing either side's behaviour, stop turning the local-SFU developer flag on for every cargo run, make the sticky call state survive a poisoned lock, keep the Call mode page at the advanced level, and tidy the docs (D3 issue number, known limit, evidence images). The branch stays one PR with one clean commit per step, ready for the user to push so that CI can run.

## Review points, checked against the code
| # | Point | Finding | Where |
|---|---|---|---|
| 1 | Conflicts, CI never ran | True: `CONFLICTING`, no checks, 18 files | Task 1 |
| 2 | Split out the SDK upgrade | Declined by the user: one PR | none |
| 3 | Local-SFU flag on for every cargo run | True: `.cargo/config.toml:15` | Task 2 |
| 4 | Drop the two evidence PNGs | True for this branch. "First binaries in plans" is out of date: `main` now has 18 in `ui-review-fixes.evidence/`, which stay | Task 3 |
| 5 | Scratchpad path in `PROGRESS.md` | True: line 3749, the only place with the path. Three other files say "not filed yet" | Task 3 |
| 6 | D8 as a user-facing limit | True: only in `PROGRESS.md` and the old plan. The README has no known-limits text for calls | Task 3 |
| 7 | Poisoned lock hides sticky members | True: `with_set` in `sticky.rs`; `take` and `drain` in `sticky_calls.rs` | Task 2 |
| 8 | Call mode at the advanced level | Follows from the rebase: on `main`, `nav_entries` lists `AudioPage::ALL` only with the switch on. Needs a test and docs | Tasks 1, 3 |

## Rules for every task
- **Build load:** `CARGO_BUILD_JOBS=4` and `--test-threads=4` everywhere (the user's terminal crashes under load).
- **Disk:** the disk is 99 % full (13 GB free on 2026-12-22). There is no `target/` directory, so the first build is a cold one. Check `df -h` first, and build with `CARGO_PROFILE_DEV_DEBUG=line-tables-only`, as CI does, to keep the test binaries small. If space runs out, stop and ask; do not delete anything outside this repository's build output.
- **Gate:**
  - `cargo fmt --all --check`
  - `CARGO_BUILD_JOBS=4 cargo clippy --workspace --all-targets -- -D warnings`
  - `CARGO_BUILD_JOBS=4 cargo test --workspace -- --test-threads=4`
  - `scripts/check-core-api.sh`, `scripts/check-app-deps.sh`, `scripts/integration-groups.sh --check`
- **Integration tests:** local stack and `.env.test` accounts only. Start from a fresh volume, and run `scripts/create-test-users.sh` before each suite (a stack that has run many suites fails wholesale). A test that fails twice in a row stops the work (AGENTS.md rule 8).
- **No push.** The controller asks the user before `git push --force-with-lease`.
- **Commits:**
  - A fix to code the branch adds goes in with `git commit --fixup=<commit that added it>`, then `git rebase --autosquash origin/main`. The original messages and `Step: rtc2.N` trailers stay.
  - Its `PROGRESS.md` note goes in the same fixup, under that step's section, as "PR #92 review".
  - Plan, ledger and evidence commits are `docs(plan): ...`.
- **Finding commits after a rewrite:** by subject or `Step:` trailer, never by an old SHA. SHAs quoted in the old ledger and evidence are historical and are not rewritten.

## Review ranges after history rewriting
`BASE..HEAD` means nothing after a rewrite, so each task keeps a local backup ref, never pushed:
- Before Task N: `git update-ref refs/backup/matrix2-rtc-review/task-N HEAD`. The ledger records the ref and its SHA.
- **Task 1 review:** `T=$(git merge-tree --write-tree refs/backup/matrix2-rtc-review/task-1 origin/main | head -1)`, then `git diff $T HEAD`. This shows exactly the conflict resolutions and the fallout fixes. `git range-diff origin/main refs/backup/matrix2-rtc-review/task-1 HEAD` shows the per-commit view.
- **Task 2 and 3 review:** `git diff refs/backup/matrix2-rtc-review/task-N HEAD` is the content change. `git range-diff` with the same ref shows where it was folded.
- The refs stay until the PR is merged.

### Task 1: Rebase onto main
Language: rust
Files: the 18 conflicting files in the table below, crates/core/src/call/sticky.rs and crates/core/tests/call_sticky.rs (fallout), any file the compiler names, PROGRESS.md
Depends on: none
Review: security

Planned against `origin/main` at `36e17f3` (merge base `b8ddeef`). Run `git fetch origin` first. If `main` has moved, repeat the `git merge-tree` check and record any new conflict in the ledger. Rebase commit by commit (no squash, no merge commit), and put each resolution in the commit that causes the conflict.

**How each conflict resolves**

| File | Resolution |
|---|---|
| `Cargo.lock` | In the SDK commit, start from `main`'s lock and apply the 0.20.0 manifest change. Every version must come from one of the two sides. Do not run a bare `cargo update` |
| `packaging/flatpak/cargo-sources.json` | Regenerate with `scripts/flatpak.sh sources`; never merge by hand |
| `PROGRESS.md` | Keep both sides, `main`'s entries first, in "Pinned versions" and at the end. Update the lock diff, and change Element Web v1.12.33 to v1.12.36 in our open items |
| `core/src/call/participants.rs` | Keep `main`'s `Arrivals` and cue code and our slot, sticky and merge code. Import `BTreeMap` and `BTreeSet`. Keep both test modules (`arrivals`, `tests`) |
| `core/src/call/watcher.rs` | See "Watcher" below |
| `core/src/call/mod.rs` | Union of the imports (`CallSounds`, `RtcMode`, `RtcModeChoice`). `Ours` carries both `allow_local` and `cues` |
| `core/src/engine/mod.rs` | After a join: emit `CallMode`, then `play_call_cue(Cue::Joined)`, then `Connected`. A repeat join of the same room still emits neither `CallMode` nor a cue |
| `core/src/api/audio.rs` | Both fields, `call_sounds` and `rtc_mode`, in the struct, the default and the serialized-shape test |
| `core/src/api/mod.rs`, `core/src/call_settings.rs` | Union of exports, imports and tests |
| `core/tests/call_ringing.rs` | Union of the imports. `is_count` keeps `main`'s `..`. Both sides' tests stay |
| `app/src/audio_settings.rs` | `ALL` has 10 pages, with `main`'s doc comment ("the list at the left of Settings") |
| `app/src/calls.rs` | Union of the imports |
| `app/src/screens/audio_settings.rs` | `main`'s imports plus `radio`. The old card's `scrollable` and `stack` go, as `main` removed that card |
| `app/tests/common/fixture.rs`, `app/tests/ui_gallery.rs` | `main`'s `settings-audio-*` names. Ours become `settings-audio-call-mode` and `settings-audio-call-mode-unavailable`, placed after `settings-audio-announce`. `PAGE_SCENARIOS` has 19 entries |
| `dev/synapse/start.sh` | Fresh volume: both `msc4354_enabled` and `msc4502_enabled`. Existing volume: keep our `sed` edits and `main`'s lk-jwt application service block |
| `scripts/integration-groups.sh` | `CALLS` has both `call_sticky` and `call_sounds` |

**Watcher.** Both sides changed the same state:
- `WatchState` keeps our `handled: HashMap<String, Handled>`, `own_declined` and `declined`, and `main`'s `calls: HashMap<String, Seen>`. Our `counts` goes: `calls` replaces it.
- `on_members` uses `main`'s `changed(..)` and `call_changed`, and our `take_waiting(..)`. `main`'s inline version would ring again after our own decline on another device.
- `recheck` prunes with our `Handled` and `own_declined` lines, and lists rooms from `calls`.
- `SLOT_EVENT` and `SLOT_ID` are no longer imported here, because `slot_for_call` replaced that read.

**Fallout that git does not report**
- `main`'s test helpers build `Membership` without our `kind` field (`participants.rs`, `watcher.rs`): add `Kind::State`.
- `ActiveCall` now has `members`: `call_sticky.rs` needs `..` in its pattern.
- `main`'s new code was written for matrix-sdk 0.19.1. Fix what the compiler names, with no behaviour change, in the SDK commit.
- The stack moves to Synapse v1.166.0, LiveKit v1.14.0 and lk-jwt-service 0.11.0. Synapse v1.166.0 still reads `msc4354_enabled` and still has the `org.matrix.msc4354` flag (checked in the image).

Acceptance criteria:
- `git merge-base HEAD origin/main` equals `git rev-parse origin/main`. No conflict marker is left (`git grep -nE '^(<<<<<<<|>>>>>>>)'` prints nothing).
- `git log origin/main..HEAD` has the same nine `feat` commits, in the same order, with trailers `rtc2.1` to `rtc2.9`; every other commit is `docs`.
- `cargo check --workspace --all-targets` passes at each of the nine `feat` commits, so the SDK commit can still be bisected and reverted alone.
- Every package version in `Cargo.lock` exists in the lock of `origin/main` or of `refs/backup/matrix2-rtc-review/task-1`. No `Cargo.toml` requirement differs from both sides. `cargo deny check` and `scripts/flatpak.sh check` pass.
- **Kept from `main`**, shown by its own tests passing unchanged except for the added `kind` field:
  - arrival cues, and call sounds settings and playback;
  - `ActiveCall.members`;
  - the advanced switch.
- **Kept from the branch**, shown by its own tests passing: sticky members, the slot rule, sticky rings and declines, `take_waiting`, the mode choice.
- **New unit tests where the two sides meet:**
  - a sticky member of another user cues once in `Arrivals::update`;
  - a member that switches from a state to a sticky membership on the same device does not cue;
  - a sticky and a state member are both in `distinct_users`, and a user with both kinds on two devices is one member and two participants.
- `call_sticky` also asserts that `ActiveCall.members` contains the sticky member.
- Starting the stack twice on one volume leaves exactly one `msc4354_enabled` line and one `msc4502_enabled` line in `homeserver.yaml`.
- The gate passes.
- `scripts/run-integration-tests.sh --group calls --test-threads=4` passes on a fresh stack; the `e2ee`, `matrix` and `timeline` groups pass once each (the SDK upgrade meets `main`'s new code there).
- The two tests that flaked before pass three runs in a row: `call_sticky::a_sticky_member_is_seen_in_an_encrypted_room` and `call_ringing::a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot`.

### Task 2: Local-SFU flag only for tests, and poisoned locks
Language: rust
Files: .cargo/config.toml, .github/workflows/ci.yml, scripts/run-integration-tests.sh, scripts/time-integration-tests.sh, README.md, docs/testing.md, crates/core/src/call/mod.rs (comments), crates/core/src/call/sticky.rs, crates/core/src/call/sticky_calls.rs, crates/core/src/call/participants.rs, crates/core/tests/common/, crates/core/tests/call_media.rs, crates/core/tests/call_sticky.rs, PROGRESS.md
Depends on: Task 1
Review: security

**Flag (point 3).** Fold into `feat(core): read Matrix 2.0 sticky call memberships`, which added it. `allow_local_sfu` itself does not change: it still needs both the value `1` and a loopback homeserver.

**Locks (point 7).** Recovering the lock alone is not enough: a panic during a refresh may have consumed SDK updates that were never applied. So a poisoned per-room entry is rebuilt from a fresh scan. Fold `sticky.rs` and the slot cache into the same commit, and `sticky_calls.rs` into `feat(core): ring with sticky call notifications and honour the rtc slot`.

Acceptance criteria:
- **Flag:**
  - `TWICECAT_DEV_ALLOW_LOCAL_SFU` is not in `.cargo/config.toml`, so a plain `cargo run` or `cargo test` keeps the refusal.
  - `run-integration-tests.sh` and `time-integration-tests.sh` export it as `1` unless the caller has set it. `run-perf-tests.sh` does not need it: its only call test uses one SFU.
  - The line in `ci.yml` goes, because CI runs the integration groups through that script. `git diff origin/main HEAD -- .cargo .github` is empty.
  - The tests that use `LK_JWT_URL_B` (in `call_media.rs` and `call_sticky.rs`) call a shared helper that fails at once, naming the variable and the script, when it is not `1`. Running one of them directly without the variable shows that message, not a timeout.
  - The README line, `docs/testing.md` and the comments in `call/mod.rs` say that only the integration scripts set it, and how to set it for one direct `cargo test` or `cargo run`. No text still says that cargo sets it, apart from historical evidence and ledger files.
- **Locks:**
  - No `.lock().ok()`, `if let Ok(..) = ..lock()` or `Err(_) => Vec::new()` on a lock is left in `sticky.rs`, `sticky_calls.rs` or the slot cache of `participants.rs`. The maps use `unwrap_or_else(PoisonError::into_inner)`, as `avatars.rs` does.
  - A poisoned per-room tracker or inbox is replaced by a newly built one, its poison is cleared, and one `warn!` is logged without room or user IDs.
  - Unit tests, seen failing first, poison a mutex by panicking in a thread that holds it. The next access returns a rebuilt value, and the access after that does not rebuild again. A poisoned cache map keeps its other entries.
- The gate passes. `scripts/run-integration-tests.sh --group calls --test-threads=4` passes on a fresh stack with the variable unset in the calling shell.
- After the autosquash there is no `fixup!` commit, and the nine `feat` commits are the only non-`docs` ones.

### Task 3: Call mode placement and docs
Language: rust
Files: crates/app/tests/ui_gallery.rs, crates/app/src/settings.rs (comment), docs/accessibility.md, README.md, PROGRESS.md, docs/plans/matrix2-rtc-mode.progress.md, docs/plans/matrix2-rtc-mode.evidence/ (task-8.md, task-9.md, final.md, the D3 draft, the two PNGs)
Depends on: Task 2
Review: final-only — tests, comments and docs; no product logic

**Before this task, the controller files the D3 issue** (the user has approved this). It uses `gh issue create` with the title and body from `docs/plans/matrix2-rtc-mode.evidence/issue-d3-url-transports-draft.md`, then passes the number `#N` to the implementer. The implementer does not post to GitHub.

Folding: the app changes and `docs/accessibility.md` go into `feat(app): choose the MatrixRTC mode in the call settings`; the README limit and the D3 number go into `feat(core): test Matrix 2.0 interop against Element Call's format`; each evidence or ledger change goes into the `docs(plan)` commit that added the text or image.

Acceptance criteria:
- **Placement (point 8):**
  - The existing test that the audio pages are listed only with the advanced switch on covers `CallMode` through `AudioPage::ALL`.
  - A new gallery test clicks through the simple Voice & audio page (`settings-voice-audio`) and finds no `RtcMode` message and no "Call mode" text.
  - `docs/accessibility.md` and the comment in `settings.rs` say ten audio pages; the list in `docs/accessibility.md` has Call mode between Announce and Diagnostics.
- **Known limit (point 6):** the README has a short "Known limits" note near the Calls feature. It says that after a crash during a Matrix 2.0 call in an encrypted room, people who joined the room, or signed in on a new device, after Twicecat joined the call can keep seeing it in the call for up to an hour (call pill, ringing and room list count), as with Element Call. This is narrower than the review's wording: people already in the room can decrypt the delayed leave.
- **D3 (point 5):**
  - `gh issue view N` shows the issue open.
  - `PROGRESS.md` gives `#N` in the open issue and ticks the "File the D3 follow-up issue" item.
  - The old ledger, `task-9.md` and the draft say it is filed as `#N`.
  - `git grep -n '/tmp/claude' -- PROGRESS.md docs` prints nothing except lines of this plan.
- **Images (point 4):** `git log --diff-filter=A --name-only --format= origin/main..HEAD -- '*.png'` prints nothing, so they are gone from the branch history too. `task-8.md`, `final.md` and the old ledger no longer point to them and give the gallery command instead. `main`'s own images are untouched.
- The gate passes. After the autosquash there is no `fixup!` commit, and the branch still has its nine `feat` commits and otherwise only `docs` ones.

## After the tasks
**Needs the user's go-ahead:**
- `git push --force-with-lease` on `feat/matrix2-rtc-mode`.
- A reply on the PR: what was done for each point, that point 2 is declined, that the PNG remark is out of date on `main`, and the narrower wording of point 6.

**Only checkable after the push (CI):**
- The full matrix on the new head, including the Windows and macOS builds of matrix-sdk 0.20. The PR must not be a draft: drafts skip those two.
- A clean run of the `calls` group, including the two tests that flaked.

**Human checks (AGENTS.md rule 9), kept unticked in `PROGRESS.md`:**
- The Call mode page inside the new Settings, in light and dark and in a custom theme. The faded "Matrix 2.0" label was very faint in the light theme before the rework.
- With the advanced switch on, the call bar's settings button leads to the audio pages and Call mode can be reached. With it off, Call mode is not listed.
- The join and arrival sounds in a call with a Matrix 2.0 member.
- The real Element Call checks already listed: audio both ways, encrypted rooms, ringing, crash. The bundled image is now Element Web v1.12.36.
- The OAuth identity reset, which the local stack cannot cover.

PLAN READY — awaiting validation
