# Evidence — Task 1: upgrade matrix-sdk to 0.20.0 with sticky events support
Commit: a351be6
Environment: local docker stack via `scripts/stack.sh up -d --wait` (Synapse, LiveKit x2, lk-jwt x2, no msc4354_enabled), accounts from .env.test, `CARGO_BUILD_JOBS=4`, `--test-threads=4`, binaries run one after another. cargo-deny 0.20.2.

## Cargo.toml requirements
Status: PROVEN
```console
$ git diff 95c769d..HEAD -- '*Cargo.toml'   (changed lines)
-matrix-sdk = { version = "0.19.1", features = [... "experimental-send-custom-to-device"] }
+matrix-sdk = { version = "0.20.0", features = ["bundled-sqlite", "local-server", "markdown", "qrcode", "experimental-send-custom-to-device", "unstable-msc4354"] }
+matrix-sdk-ui = { version = "0.20.0", features = ["unstable-msc4354"] }
+matrix-sdk-crypto = "0.20.0"
```
Only these three lines changed in Cargo.toml.

## Cargo.lock versions; ruma 0.18.0
Status: PROVEN (lock diff recorded in PROGRESS.md "Pinned versions", line 25; its text lists 3 added, 1 removed, 42 changed)
```console
$ cargo tree -p twicecat-core -i ruma | head -2
ruma v0.18.0
├── matrix-sdk v0.20.0
$ grep -A1 '^name = "<p>"$' Cargo.lock    (matrix-sdk, -ui, -crypto, ruma, ruma-events, ruma-client-api)
matrix-sdk 0.20.0 / matrix-sdk-ui 0.20.0 / matrix-sdk-crypto 0.20.0 / ruma 0.18.0 / ruma-events 0.36.0 / ruma-client-api 0.26.0
```
Note: I did not independently recompute the lock diff; I only confirmed PROGRESS.md contains it. "No other direct dependency changed" holds for Cargo.toml (above).

## Breaking changes fixed, delayed leave unchanged
Status: PROVEN
```console
$ git diff 95c769d..HEAD -- crates/core/src/call/own_membership.rs   (changed lines)
-    unstable_v1 as update_delayed_v1, unstable_v2 as update_delayed,
+    msc4140_v1 as update_delayed_v1, msc4140_v2 as update_delayed,
-    let request = delayed_state_event::unstable::Request::new_raw(
+    let request = delayed_state_event::msc4140::Request::new_raw(
$ cargo test -p twicecat-core --lib -- --test-threads=4 own_membership
test call::own_membership::tests::every_update_carries_the_access_token ... ok
test call::own_membership::tests::a_server_without_the_action_path_gets_the_older_request ... ok
test call::own_membership::tests::an_unknown_delay_id_is_not_retried_on_the_older_path ... ok
(+10 more) test result: ok. 13 passed; 0 failed
```
force_auth is still at own_membership.rs:96; the three tests (header on all actions, v1 fallback, M_NOT_FOUND not retried) are unmodified by the diff and pass.

## cargo deny, flatpak
Status: PROVEN
```console
$ cargo deny check
advisories ok, bans ok, licenses ok, sources ok
(warnings advisory-not-detected: RUSTSEC-2026-0319 anymap2, RUSTSEC-2026-0459 libsqlite3-sys, both ignores in deny.toml now unused)
$ scripts/flatpak.sh check
ok: packaging/flatpak/cargo-sources.json matches Cargo.lock
ok: 10 downloads in packaging/flatpak/io.github.ga_lep.Twicecat.yml match scripts/checksums/
```
For the human: no new ignore; two stale ignores can be removed. I ran `check` (cargo-sources.json matches the lock) rather than re-running `sources`, to leave the repo unchanged. The fmt/clippy/workspace-test gate was not re-run by me.

## Ignored integration tests on the local stack
Status: PROVEN
```console
$ cargo test -p twicecat-core --test call_signalling -- --ignored --test-threads=4
test result: ok. 3 passed; 0 failed   (exit=0)
$ ... --test call_ringing
test result: ok. 6 passed; 0 failed   (exit=0)
$ ... --test call_media
test result: ok. 9 passed; 0 failed   (exit=0)
$ ... --test rtc_stack
test result: ok. 3 passed; 0 failed   (exit=0)   (includes delayed_state_event_is_sent_by_the_server)
$ ... --test timeline_live
test result: ok. 6 passed; 0 failed   (exit=0)
```

## Commit message and trailer
Status: PROVEN
```console
$ git log -1 --format='%s'
feat(core): upgrade matrix-sdk to 0.20.0 with sticky events support
(body ends with "Step: rtc2.1")
```

Cleanup: `scripts/stack.sh down -v` run, no twicecat containers left. Only this file was added to the repo.
