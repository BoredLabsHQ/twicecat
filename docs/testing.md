# Testing

## The local homeserver

Tests and manual checks run against a Synapse and a LiveKit server in Docker, with the throwaway accounts in `.env.test`. Never use a real account. Starting it needs Docker, `curl` and `jq`:

```bash
scripts/stack.sh up -d --wait
```

```bash
scripts/create-test-users.sh
```

Then start the app on it:

```bash
cargo run --release -p twicecat-app -- --ephemeral --homeserver http://127.0.0.1:8008
```

`scripts/run-integration-tests.sh` runs the tests that need these servers, and `scripts/stack.sh down -v` removes them with their data. To use other ports, copy the lines to change from `.env.test` into `.env.local`.

## The tiers

Every test has a tier. The tier says what a failure means, where the test runs and whether it can block a merge. Plan: `docs/plans/ci-speed.md`.

| Tier | A failure means | Runs | Blocks a merge |
|---|---|---|---|
| 1. Validation: unit, property, golden and pixel, layout | The code does something wrong. Deterministic: no network, no wall clock | `lint` and `test`, every push | Yes |
| 2. Integration: the `#[ignore]` tests that need the local homeserver and LiveKit | A feature is broken across components | the 5 `integration` groups (`scripts/integration-groups.sh`) | Yes |
| 3. Regression: a test written for a fixed bug | The bug is back | tier 1 or 2, named `regression_<what>`, with the issue or commit in its doc line | Yes |
| 4. Performance indicators: `perf_` tests, the profile examples | Nothing. A number moved | the `perf` workflow, one test at a time | Never |
| 5. Human: `hardware_`, `keyring` | Real devices behave differently | by hand, listed in `PROGRESS.md` | No |

## Rules
- **R1. A gate never asserts a rate or a duration of the machine.** It asserts a behaviour: order, completeness, content, state, "it made progress". "Made progress" uses a floor far below the nominal rate, so that a stalled stream fails and a slow runner does not (video: at least 5 fps against 30).
- **R2. A wall-clock bound in a gate guards against a hang.** It is at least 1 s and at least two orders of magnitude above the typical time. When a hang already blocks the test by itself, there is no bound.
- **R2b. A wait for an event has a generous timeout that CI scales.** `common::DEFAULT_TIMEOUT` is 30 s, and 90 s in the integration groups (`TWICECAT_TEST_TIMEOUT_SECS`, read when the tests are built). A shared 4-core runner runs Synapse, LiveKit and two debug cores at once; a timeout only ends a wait that has failed, so a long one costs a passing run nothing. A test that must see something happen resends or retries until then, as a client does, and does not rely on one message arriving within a window.
- **R3. Speed has an expectation, not a threshold.** A `perf_` test records a value with `twicecat_perf::record(name, value, unit, Expect::AtLeast(28.0))`. Outside the expectation the run prints `perf: ... OUTSIDE` and, under GitHub Actions, a `::warning` annotation. The test still passes.
- **R4. Performance is measured alone.** `scripts/run-perf-tests.sh` runs one `perf_` test at a time. A rate measured in the middle of a parallel run measures the contention, not the code.
- **R5. A test that has both a behaviour and a speed to check is split.** The behaviour stays a gate. The speed goes to a `perf_` test that reuses the same setup helper. A human-run test (tier 5, which nothing gates on) may record inline instead.

## Naming
The prefix is the selector, as `hardware_` already is.
- `perf_`: tier 4. The gates skip it: `cargo test --workspace -- --skip perf_`. The tests never fail on a value, so the plain `cargo test --workspace` of the agent gate runs them harmlessly.
- `hardware_`: tier 5, needs a device. `keyring`: tier 5, needs a desktop session. Both are skipped in the CI integration groups.

## Recording an indicator
```rust
use twicecat_perf::{Expect, record};

// In a dev-dependency: twicecat-perf = { path = "../perf" } (std only).
record("call_video.camera.received_fps", fps, "fps", Expect::AtLeast(28.0));
```
`$TWICECAT_PERF_FILE`, when set, collects one JSON line per value. `scripts/perf-report.sh CURRENT.jsonl [BASELINE.jsonl]` turns the file into a table with the change against an earlier run. Neither ever fails a build.

## Running them
```bash
scripts/run-perf-tests.sh             # all perf_ tests; the #[ignore] ones need the local stack
scripts/run-perf-tests.sh --no-stack  # only those that need no homeserver
scripts/run-perf-tests.sh --check     # every file with a perf_ test is listed in the script
```
The values go to `target/perf/<timestamp>.jsonl`. A new `perf_` test in a file the script does not list fails `--check`, which the `lint` job runs, in the same way `integration-groups.sh --check` places a new homeserver test in a group.

## The UI gallery
The gallery draws every screen, in every colour set, mode and density, to PNG files with an `index.html`, without opening a window:

```bash
TWICECAT_GALLERY_DIR=target/ui-gallery cargo test -p twicecat-app --test ui_gallery -- --ignored
```
It uses the software renderer and shows no menus or tooltips, so it does not replace a look at the real window. The screenshots in the README are of the real window, on the local homeserver with made-up accounts.

## Linux in a container
The PipeWire, X11 and evdev code compiles on Linux only. `scripts/linux-container.sh` lints, builds and tests it on any machine with Docker, in an Ubuntu 26.04 image as CI's (`dev/linux-test`):

```bash
scripts/linux-container.sh lint                  # as the lint job
scripts/linux-container.sh test                  # unit and doc tests, as the test job
scripts/linux-container.sh capture               # needs PipeWire or X11: no CI job runs these
scripts/linux-container.sh integration timeline  # one homeserver group
scripts/linux-container.sh clean                 # removes the image and its volumes
```
It works on a copy of the working tree, uncommitted files included. The `capture` tests run with their own PipeWire, WirePlumber and X server: virtual devices only, nothing of the machine's own. Real screens, cameras, portals and GPUs stay human checks.

## Tests known to be unreliable
Seen on `main` too (2026-12-27), so not a sign that a change broke something. Remove a line when its cause is fixed.

| Test | Where | What happens |
|---|---|---|
| `call_media`, several tests | Windows, all nine at once | A wait for a participant times out in about 4 runs of 10, a different test each time. The cause is not known. One test alone passes |
| `avatars::avatar_is_fetched_once_through_the_sdk_media_cache` | Windows | Always fails: it reads a database file that SQLite keeps locked |
| `log_hygiene::no_secret_reaches_the_logs_or_the_disk` | Windows | Always fails: its self-check expects `/` in a path |

## Where the numbers go
The `perf` workflow runs on pushes to `main`, on demand and on a pull request with the `perf` label. It uploads `perf.jsonl` and writes the table into the job summary, with the change against the last successful `main` run. It is not a required check. The table renders on the run's **Summary** page (the first entry on the left of the run, above the jobs); the step's log shows the same table as plain text.

## What CI runs

```mermaid
flowchart LR
    push([Push or pull request]) --> changes["<b>changes</b><br/>only documentation?"]
    push --> checks["<b>checks</b><br/>rules that need no build"]
    changes -->|code changed| lint["<b>lint</b>"]
    changes -->|code changed| test["<b>test</b><br/>Linux x86-64 and arm64,<br/>Windows and macOS when ready"]
    changes -->|code changed| integration["<b>integration</b><br/>5 groups"]
    integration --> iok["<b>integration-ok</b>"]
    checks --> ok(["<b>ci-ok</b>"])
    lint --> ok
    test --> ok
    iok --> ok
```

- Every push: `changes`, `checks`, `lint`, the Linux `test` legs (x86-64 and aarch64) and the 5 integration groups: `noise-reduction` (no server), `timeline`, `matrix` and `e2ee` (Synapse alone) and `calls` (Synapse, LiveKit and lk-jwt).
- Also Windows and macOS: on `main`, on a manual run, and on a pull request that is **ready for review**. A draft pull request skips them; marking it ready starts a full run. They stay required for a merge, because they find real bugs Linux cannot see (a Cmd-versus-Ctrl key test).
- A pull request that changes only markdown and `docs/` skips `lint`, `test` and the integration groups.
