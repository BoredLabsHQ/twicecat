# Rules for maintainers and coding agents

1. **One step at a time, in order.** Don't start a phase until the previous phase's acceptance checks pass and the human has signed off its checkpoint.
2. **Never code from remembered APIs.** Before using any `matrix-sdk`, `matrix-sdk-ui`, `iced`, or `livekit` API, confirm it exists in the pinned version: read the crate source in the Cargo registry, `cargo doc` output, and the SDK's `examples/`. These crates change between releases.
3. **Never change pinned dependency versions** without asking.
4. **Gate every step** on `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`. All must pass before committing.
5. **One commit per step, as a Conventional Commit.** Message `<type>(<scope>): <summary>` with a `Step: phaseN.M` trailer; scope is the crate or area (`core`, `audio`, `ptt`, `app`, `ci`, `dev`, `packaging`, `scripts`, `plan`). On branches other than `main`/`master` only `feat`, `fix` and `docs` commits are allowed (`fix` is for a bug in code that is already on `main`; a bug in code the branch itself adds is folded into the commit that added it): a refactor, test, ci, build or chore change is folded into the commit it belongs to (`git commit --fixup=<sha>`, then `git rebase --autosquash <base>`; `git push --force-with-lease` on the feature branch only), so the branch reads as one clean commit per step. Plans, ledgers and doc-only changes are `docs`. Keep `PROGRESS.md` updated in the same commit: step done, checks run, open issues, anything left for the human.
6. **Test only against the local homeserver** from `docker-compose.yml`, with test accounts from `.env.test`. Never use real accounts or credentials; never log tokens, keys, or message bodies.
7. **Keep the architecture boundary.** `crates/app` talks to `crates/core` only through its command and event API and never depends on `matrix-sdk` directly; a CI check enforces this.
8. **Stop and ask the human** when a step needs credentials, certificates, or a real account; when an API the roadmap names doesn't exist in the pinned version; when an MSC is ambiguous; when a test is flaky twice in a row; or when a fix would substantially rewrite another phase's code.
9. **Don't mark unverifiable work done.** Rendering, audio, Wayland hotkeys, and OS permission dialogs go on the human checkpoint list in `PROGRESS.md`.

The scripts and CI refer to these rules by number: add new ones at the end.

## Where things are
- [`README.md`](README.md): the overview and how to run the app. [`docs/README.md`](docs/README.md) is the index of the guides.
- [`docs/architecture.md`](docs/architecture.md): the crates, the commands and events between app and core, how a call is joined.
- [`docs/building.md`](docs/building.md): what each OS needs, the build variants, packages, disk use.
- [`docs/testing.md`](docs/testing.md): the local homeserver, the test tiers and their rules, the Linux container, the tests known to be unreliable.
- `docs/plans/`: a plan and a progress ledger per phase. `PROGRESS.md`: what was done and checked, and the human checkpoints. It is over 1 MB: search it, or read its end; never load it whole.

## Code
- One source of truth: before writing a helper, a constant or a check, search for the one that exists. Move it to where both callers reach it; don't copy it.
- One function, one job. Split a function when its parts can be named, not to reach a line count.
- Comments only explain what is hard to see in the code: a reason, a limit, a surprise in an API. Put them above the function, short. No comments that repeat the code, tell its history or cite a plan.
- A refactor changes no behaviour. Report a bug found on the way; fix it in its own commit.

## Checking a change
- While working, check only what changed: `cargo clippy --workspace --all-targets -- -D warnings`, then `cargo test --workspace --lib -- <name>` or `cargo test --workspace --test <file>`. Before the commit, the whole gate of rule 4.
- `cargo test --workspace $(scripts/unit-test-targets.sh)` and `cargo test --workspace --doc` together run the same tests as rule 4's `cargo test --workspace`, without linking the 30 or so homeserver test programs that would run nothing.
- **Code for one OS compiles only there.** After touching anything under `cfg(target_os = "linux")`, an import it uses or a file beside it, run `scripts/linux-container.sh lint`, and `test` or `capture` when it does something. It needs Docker only and works from Windows and macOS.
- After touching calls, sync, rooms or encryption, run the matching group of `scripts/integration-groups.sh --names` against the local stack.
- When a test fails, run the same test on `main` before blaming the change or the test. [`docs/testing.md`](docs/testing.md) lists those that fail there too.
- On Windows, use Git Bash for the scripts and set `LK_CUSTOM_WEBRTC` ([`docs/building.md`](docs/building.md)).

## Machine and session limits
- Limit the build jobs (`-j 6`, or `CARGO_BUILD_JOBS=6`): a job can take 2 GB of memory, and Docker's virtual machine holds up to half of it. "The paging file is too small" or a compiler crash means the memory or the disk is full, not that the code is wrong.
- Don't build in two places at once, and don't time or judge a call test while something compiles.
- Work in one session. Ask, with an estimate of the cost, before starting subagents or a workflow.
- Stop what you started (the app, the stack, Docker) when it is no longer needed.

## Disk space and SSD wear
Rust builds write a lot: one full set of debug builds is 27 to 35 GB, a set is added for each new mix of features, packages and flags, and nothing is ever deleted. This fills the disk and wears the SSD, which is rated for a total amount written. So write less first, then clean.

Write less:
1. Keep one mix. Use `--workspace` and choose tests with `--lib` or `--test`, not `-p`. Don't change `RUSTFLAGS`, profile or `CARGO_INCREMENTAL` settings between runs.
2. Use clippy or `cargo check` to see whether code compiles. Don't build or link for that.
3. Leave the homeserver test programs out unless you run them (`scripts/unit-test-targets.sh`, above).
4. Don't run `cargo clean` to fix an error: a clean build writes everything again. Clean for space only.
5. No second `target` directory for an experiment unless it is needed. Delete it straight after.

Clean, at the start of a session and before the last checks:
1. Look at the free space: `df -h .`. Under 50 GB, clean before building.
2. `scripts/trim-target.sh 40` removes `target/debug` when it is over 40 GB. Release builds stay.
3. Delete what you made: scratch builds, extra `git worktree`s with their `target`, `target/ui-gallery`.
4. Docker: `docker system df`, then `scripts/linux-container.sh clean` when the container is no longer needed, and `docker builder prune`.
5. Ask before deleting what you did not make: the `twicecat_synapse-data` volume, other images, `~/.cache/twicecat`, another worktree.

[`docs/building.md`](docs/building.md#disk-use) has the measurements and how to shrink Docker's disk file on Windows.
