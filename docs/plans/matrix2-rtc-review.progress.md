Task 1: started
  backup: refs/backup/matrix2-rtc-review/task-1
Task 1: rebased onto origin/main 36e17f3 (checked with `gh api`; `git fetch` was refused by the SSH agent). No conflict outside the plan's table. Blocked: two `call_sounds` tests fail in the `calls` group (twice), and `cargo deny check` fails on advisories fixed in matrix-sdk 0.20.1; see PROGRESS.md. Integration runs used COMPOSE_PROJECT_NAME=twicecat-review, leaving the `twicecat` volume of the other checkout alone.
Task 1: matrix-sdk family moved to 0.20.1 (approved), folded into the SDK commit. `call_sounds` failures fixed: test isolation in `call_ringing.rs`, folded into "ring with sticky call notifications". Still blocked: `rooms::an_encrypted_room_is_created_invited_and_accepted` failed twice in the `matrix` group; see PROGRESS.md.
Task 1: rooms failure was a test race exposed by matrix-sdk 0.20.1 (create_room marks encryption before sync); fixed in the SDK commit, matrix group passes (2026-12-26). Acceptance checks met; review pending. Lock note: the nine matrix-sdk 0.20.1 versions are on neither side, by the approved move.
Task 1: complete (3443006..3a4e4b1, rebased, gate ok, review PASS)
  notes: Cargo.lock has three dependency edges neither side had (itertools 0.13 in prost-build/prost-derive, getrandom 0.3 in tempfile), to restore in Task 2; two stale deny.toml ignores (human item); SDK commit message says 0.20.0 while the lock is 0.20.1; watch the call_ringing timeouts; docs/accessibility.md page count (Task 3)
Task 2: started
  backup: refs/backup/matrix2-rtc-review/task-2
Task 2: complete (a73195c..72b877f, gate ok, review PASS)
  notes: calls group passed on a fresh stack with the variable unset (implementer run, all 10 binaries, call_ringing 15/15); suggestions: re-wrap one doc line in call/mod.rs, PROGRESS.md says one test needs the second call service where three are guarded
Task 3: started
  backup: refs/backup/matrix2-rtc-review/task-3
  D3 issue: #115
Task 3: complete (ba61df4..0d94560, gate ok, review skipped (final-only))
  notes: the /tmp/claude grep still matches custom-theme and sidebar-customization evidence already on main
Final review: VERDICT: PASS
