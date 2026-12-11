Task 1: started
Task 1: complete (95c769d..a351be6, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-1.md
  notes:
  - Round 1: security PASS with a Medium finding (a cancelled OAuth identity reset could be reported as Success under 0.20.0's commit-after-upload); fixed with `reset_uploaded` (identity must differ from before) and auth data carried in ResetStep::Approve; folded into a351be6; re-audited and re-reviewed.
  - Security Low: `before` comes from local_master_key, which returns None on a failed read too; an unknown baseline is treated as "no identity", so a cancel could still look like an upload. Fix: baseline from server_master_key (Option<Option<_>>), unknown -> cannot check. (Also raised by the code review.)
  - Security Low (pre-existing, also in 0.19.1): a late cancel_reset task can cancel the next reset's handle with op.cancelled == false -> reported Success. Fix: generation counter.
  - Info: media fetcher ignores SDK RequestConfig, so downloads have no timeout (pre-existing).
  - Human: OAuth identity reset untested on the local (UIA) stack; stale deny.toml ignores RUSTSEC-2026-0319 and -0459 to remove; rand 0.10.3->0.10.5 and mime 0.3.17->0.3.18 moved within their requirements (lockfile only) — confirm OK.
  - Evidence did not re-run `scripts/flatpak.sh sources` (check passes).
Task 2: started
