Task 1: started
  backup: refs/backup/matrix2-rtc-review/task-1
Task 1: rebased onto origin/main 36e17f3 (checked with `gh api`; `git fetch` was refused by the SSH agent). No conflict outside the plan's table. Blocked: two `call_sounds` tests fail in the `calls` group (twice), and `cargo deny check` fails on advisories fixed in matrix-sdk 0.20.1; see PROGRESS.md. Integration runs used COMPOSE_PROJECT_NAME=twicecat-review, leaving the `twicecat` volume of the other checkout alone.
