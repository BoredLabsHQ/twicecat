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
Task 2: complete (1249503..a2e6dfd, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-2.md
  notes:
  - shellcheck (docker koalaman/shellcheck:stable): clean at error severity; default run reports two SC3028 (`UID` in POSIX sh) warnings that were already there before this task.
  - Existing-volume idempotence proven on a simulated old volume (line deleted, restarted -> 1), not a true pre-change volume.
  - Info: the existing-volume sed needs GNU sed (the Synapse Debian image has it); a volume with no `experimental_features:` header gets no flag silently (the new test would catch it).
  - Dev quirk (not this diff): restarting synapse alone or together with livekit/lk-jwt breaks their shared netns; use `up -d --force-recreate --wait`. A fresh volume needs scripts/create-test-users.sh.
Task 3: started
Task 3: complete (cd36789..8994104, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-3.md
  notes:
  - Five security audit rounds, four fix rounds folded into 8994104. The user chose to fix rounds 3 and 4. Fixed: per-sender (8) and remote-SFU (8, one new per sender) caps; remote service URL rule (no private/loopback, no query/fragment/userinfo, no redirects, reply LiveKit URL checked, 64 KiB reply cap); loopback only with TWICECAT_DEV_ALLOW_LOCAL_SFU=1 AND a loopback homeserver; sticky tracker (call/sticky.rs) instead of cloning live() per tick; slot fetch single-flight, only M_NOT_FOUND = no slot, cache per own user; device_id/member.id validation; ParticipantId = user:device (approved deviation from the plan's "UUID is the ParticipantId"); per-SFU video gating like audio; trackers cleared on logout.
  - Accepted, left on purpose: slot check fails open on an error with nothing known before (15 s retry); DNS names resolving to private addresses; several accounts can each take one SFU slot; a Lagged rescan clones all live events once.
  - Security Low (round 5): the tracker orders by local expires_at, not the SDK's rank (ots + duration, event ID), so a skewed/out-of-order update can leave a ghost (up to ~1 h) or hide a re-join; fix: rescan on a rejected update, or store (order_ts, event_id).
  - Security Low: a ghost can survive the post-Lagged rescan (live() has no tombstones); fix: rescan from unexpired() or the same rescan-on-rejection.
  - Security Low: the SessionChange::UnknownToken path (engine/mod.rs ~3240) doesn't call forget_sticky_memberships.
  - Info: future-dated origin_server_ts ranks first under the 256 cap; own_livekit_service fails rather than trying the next transport if the first is refused; every joined room holds a broadcast receiver.
  - Review: the merge_memberships comment says the per-sender cap keeps the longest-valid, but it sorts by joined_ms (the tracker cut uses expires_at); parse_rtc signature differs from the plan (takes &RtcEvent); has_active ignores slot/joined filters (re-count every 2 s, cheap); membership.rs +850 lines, consider a remote-address module; is_rtc allocates per event; the tracker refresh closure has no unit test (integration only).
  - Evidence: the mutation check was quoted from PROGRESS.md, not re-run; the Lagged and 2 s recheck wake-ups are not forced from outside.
  - Dev flag: `.cargo/config.toml` sets TWICECAT_DEV_ALLOW_LOCAL_SFU=1 for cargo run/test; it is only effective with a loopback homeserver.
Task 4: started
