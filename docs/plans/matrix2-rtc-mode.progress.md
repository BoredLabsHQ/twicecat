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
Task 4: complete (bfbc03a..c5c7430, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-4.md
  notes:
  - Review round 1 FAIL (critical): the sticky join wrote the intent as `application["m.call.intent"]`; Element Call's sticky format (js-sdk MembershipManager.ts makeMyMembership) uses `application.intent` with the stable `m.audio`/`m.video`. Fixed, the test now compares the whole content, the Task 3 fixture's intent became `m.video`, and plan D2 is corrected. Checked against js-sdk HEAD, not necessarily the version EC 0.30.1 pins: Task 9 should confirm against a captured EC event.
  - Deviation accepted: on rejoin in sticky mode the old delayed leave is FIRED, not cancelled (the plan text was updated).
  - Fix round also: supports_sticky_events() is queried only for Matrix2; `matrix_sdk::room::futures` is in SECRET_LOG_TARGETS (hides the SDK's info!(delay_id); that module has no warn/error).
  - Accepted security Lows: encrypted delayed leave unreadable by later joiners (D8); a rejoin storm can fill the 8-per-sender cap with our own leaves; a single failed hourly re-send makes the join flap; at RUST_LOG info or lower the delay ID still appears in the SDK's `send{uri=.../delayed_events/<id>}` HTTP span (default filter hides it; the fix would mean silencing matrix_sdk::http_client); our own "gone" detection keys on user:device, so an old state membership of ours can hide a lost sticky join until it expires.
  - Open: sticky sending in an encrypted room is not integration-tested; to be covered in Task 5.
  - Review: the shared Arc<StdMutex<String>> member ID in Format::Sticky deserves a comment; the `capabilities` field js-sdk can add to `application` is omitted.
  - Evidence: the mutation check was not re-run; the Matrix2-without-server-support fallback is covered by unit tests only (the local server supports sticky events).
Task 5: started
Task 5: complete (c39dd5c..c1f2d82, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-5.md
  notes:
  - Covers the Task 4 open item: Matrix2 sticky sending in an encrypted room (mixed-mode encrypted test; keyless listener gets noise, Gcm).
  - Security Low / review: after our own sticky rejoin, our key isn't re-sent under the new member_id. The review found js-sdk peers keep decrypting (LiveKit identity user:device unchanged; applied keys are kept until the session ends). Optional hardening: re-send the current key to all when our member_id changes.
  - Not covered end to end: stable key from a Matrix2 sender to a Matrix2 recipient (unit tests only); Task 9 human check (encrypted call with Element Call in Matrix 2.0 mode, both directions).
  - Info: keys are accepted without a matching membership (bound to the sender's own user:device, so harmless; js-sdk holds them back); our legacy content lacks the newer media_key/member_id fields js-sdk also sends (compatible via fallback).
  - Review: the integration test's doc comment says alice's m.rtc.encryption_key reaches carol, but carol is a state member and gets the legacy event; fix the comment. Add a comment that a missing sender_device skips the device check in parse_key (unchanged behaviour).
  - Evidence: Olm AllDevices and the key target sender:claimed_device_id are shown end to end (audio decrypts) only.
Task 6: started
Task 6: complete (4f0ebd9..fa1ff2d, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-6.md
  notes:
  - Security round 1 (PASS with a Medium) fixed: decoy sticky notifications/declines could crowd real ones out of the per-room cap; select() now filters on SDK key fields (slot key, one per sender; declines only ours or keyed by our sent notification) before the cap, newest first. Also fixed: our own declines remembered (own_declined); handled `keep` tier; one CallDeclined per decliner.
  - Review round 1 FAIL (critical L3) fixed: a waiting ring rang after our own decline; own_decline drops the waiting entry and take_waiting skips declined ones. Also: own declines first in select(); origin_server_ts clamped before ranking.
  - Accepted: 16 colluding accounts can crowd a sticky-only ring or decline, including pushing out our own sticky decline (the timeline path is unaffected; per-tier caps would harden it); the SDK's 5,000-entry sticky map cap; rescans clone the room's sticky map on Lagged/Closed; a cold slot fetch can hold sync up to 3 s once per room per TTL; a closed slot is noticed within the slot-cache TTL (up to 15 s); a non-own decline arriving a tick before its notification; other users can fill the handled `keep` tier.
  - Review warnings: race in on_notification (an own decline processed during the slot/membership awaits doesn't stop ring() or the waiting insert; fix: re-check has_declined under the lock in ring() and before waiting.insert); a sticky decline of our notification that arrives before set_sent is dropped from the sticky path (ms window; timeline still delivers).
  - Human (Task 9): ring and answer/decline between Element Call in Matrix 2.0 mode and Twicecat, both directions.
  - Evidence: carol's received copy carrying msc4354_sticky is shown indirectly (the assertion reads alice's raw event; carol's ring fires only via the sticky path).
Task 7: started
Task 7: complete (8b1e9d1..a86fdcb, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-7.md
  notes:
  - Review warning (a), carried into Task 8: a JoinCall for the room we're already in (engine/mod.rs ~1903) emits Connected without a preceding CallMode; the app must keep the last CallMode per room (or the engine should re-emit it there).
  - Review warning (b) / security Low: the "first member" read (ringing decision) now happens before the delayed-leave schedule and the feature check (up to ~40 s earlier in the slow paths), widening the double-ring/no-ring window for simultaneous joins; fix: re-read active_memberships for `first` just before send_membership.
  - Review warning (c): CallModeSupport can arrive more than once (false after a failed check, then true on retry); the doc says "once per session". Reword; the app treats the latest value as current.
  - Security Low (accepted by the rule): a member can publish one sticky membership and leave, so an Automatic join picks Matrix 2.0 for an empty-in-practice call; the mode isn't revisited within a join.
  - Review suggestions: deduplicate the two bounded feature-check blocks in join; rename `final_` in the engine test.
  - Flake: call_sticky `a_sticky_member_is_seen_in_an_encrypted_room` timed out once in a full run (participants [alice]); it passed alone and on re-run. AGENTS.md rule 8: stop if it flakes again.
  - Evidence: "chosen before the delayed leave" and "kept for rejoins" are shown by code inspection only.
Task 8: started
Task 8: complete (5079df8..3b0a6df, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-8.md (+ two gallery PNGs, first images in an evidence folder; drop them if unwanted)
  notes:
  - iced 0.14 radio has no disabled state: Matrix 2.0 without server support is a faded radio whose click is ignored in the handler, plus the note "Your homeserver does not support it". iced radios take no keyboard focus anyway (same as the Appearance radios).
  - Review warnings: the faded label uses background.strong.color and is very faint in the light gallery shot (controller looked at it); consider muted text with only the dot/border faded. A blocked radio keeps the normal cursor. A blocked Matrix 2.0 shows two stacked notes.
  - Security Info: the Matrix 2.0 block is app-side only; the core still falls back to Compatibility when the server lacks support (Task 4).
  - The app keeps the last CallMode per room (re-join of the same room sends Connected without CallMode, Task 7 warning (a)).
  - Human (rule 9), unticked in PROGRESS.md: page renders in light and dark; the disabled state and note read well; the call bar's settings button reaches the page during a call; the "This call uses" line is right in Matrix 2.0 and Compatibility calls; the choice survives a restart.
Task 9: started
Task 9: complete (d91aeaf..941f38d, gate ok, security PASS, review PASS, evidence PROVEN)
  evidence: docs/plans/matrix2-rtc-mode.evidence/task-9.md
  notes:
  - D3 follow-up issue not filed yet: posting to GitHub waits for the user's go-ahead. Durable draft: docs/plans/matrix2-rtc-mode.evidence/issue-d3-url-transports-draft.md. PROGRESS.md still points at the scratchpad copy; update that line with the issue number once filed.
  - Security Low / review: the two matrix2 interop tests are named "...hear_each_other" but assert one direction (alice hears carol, 0.2999 / 0.2998); carol only validates alice's membership. Two-way audio is on the human checklist. Rename or add carol's subscription later.
  - Review suggestions: the `format!("{}==", ...)` padded key line wants a comment or the e2ee padded_base64 helper; the README line was an unrequested (accurate) addition.
  - Flake: call_ringing `a_sticky_ring_from_a_state_member_rings_when_there_is_no_slot` failed once in the implementer's run (assert at call_ringing.rs:901), passed on re-run and in the evidence run. Both known flakes passed in the evidence run.
  - The bundled Element Web's EC Matrix 2.0 support is unknown (element profile not started); on the human checklist with the EC version.
Final evidence: EVIDENCE: PROVEN (docs/plans/matrix2-rtc-mode.evidence/final.md)
Final review: VERDICT: PASS
  warnings (not fixed; for the user):
  - W1: D3 follow-up issue unfiled (awaits the user's go-ahead); PROGRESS.md line ~3740 points at the scratchpad draft instead of docs/plans/matrix2-rtc-mode.evidence/issue-d3-url-transports-draft.md.
  - W2: two one-off flakes in the new sticky paths (call_sticky encrypted-room member, call_ringing no-slot ring). Possible real race: a sticky m.rtc.member arriving before its megolm key may never be re-read by the tracker in call/sticky.rs if the SDK doesn't emit `updated` on decryption. Unconfirmed.
  - W3: plan Task 3 (line ~213) still says the UUID is the ParticipantId; the code deliberately uses user:device.
  - W4: jwt::service_url_allowed now rejects query/fragment/userinfo for our own homeserver's service in every mode, so "Compatibility unchanged" isn't strictly true.
  suggestions: one MAX_MEMBER_ID constant; a shared keyed cache for sticky.rs/sticky_calls.rs; dedupe the bounded feature check in join; comment CI's duplicate dev flag; inconsistent Step trailers on ledger commits; tidy the remote_service_allowed doc comment; rename the one-direction "hear_each_other" tests.
Post-final fixes (user asked: "fix the open warning then push branch"): W2, W3, W4 and the one-direction interop tests fixed and folded into their feat commits (rebase; branch head 8b0ddd1 -> 6a1ee61). Gate ok, security PASS (no findings), review PASS.
  - W2: not a tracker gap. matrix-sdk-base 0.20.0 parks undecryptable sticky events and publishes them as `added` when the key arrives (documented in call/sticky.rs). A tiny SDK-internal window remains, unfixable from here. The flakes were test races (call_ringing ring_from_state_member; call_sticky interop test reading with two `Seen`s), plus stack degradation after ~25 suites (run create-test-users.sh on a fresh volume between suites).
  - Rule 8 deviation, for the human to accept: `alice_and_a_simulated_element_call_member_hear_each_other` failed twice in a row during the fix work; the implementer found and fixed the cause (test race) instead of stopping to ask.
  - Fresh-stack runs: call_sticky 12/12 x3, call_ringing 14/14 x3, call_settings, call_media 9/9.
  - Review nit: a PROGRESS.md line starts lowercase ("another member's service URL must be a plain base").
  - W1 (D3 follow-up issue) still unfiled: not asked for.
