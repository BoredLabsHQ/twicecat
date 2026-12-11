#!/usr/bin/env bash
# The CI groups of the ignored integration tests: which test binaries each
# `integration` job runs, and which part of the local stack it starts. Entries
# are <package>:<binary>, where <binary> is the test file name without .rs, or
# `lib` for the package's unit tests.
#
# Usage:
#   scripts/integration-groups.sh --names       prints the group names
#   scripts/integration-groups.sh --list G      prints the entries of group G
#   scripts/integration-groups.sh --stack G     prints what group G needs started:
#                                               none, synapse (Synapse alone) or
#                                               full (Synapse, LiveKit, lk-jwt)
#   scripts/integration-groups.sh --check       fails unless every test file with
#                                               ignored tests, and every package
#                                               whose src has ignored tests, is in
#                                               exactly one group (or in
#                                               NOT_GROUPED below), and no file
#                                               that joins a call is in a group
#                                               without LiveKit; needs no stack
#
# Grouped by what the tests cover, so a failing job names the area that broke,
# and a group starts only the services it needs: LiveKit is not started where no
# test joins a call. A new test file with `#[ignore` fails --check until it is
# placed here. --check reads the sources only: it does not know the `--skip
# keyring --skip hardware_` filter, so a binary whose ignored tests are all
# skipped goes in NOT_GROUPED.
set -euo pipefail
GROUP_NAMES="noise-reduction timeline matrix e2ee calls"
# The DeepFilterNet3 cleaning test (needs scripts/fetch-models.sh, no server).
NOISE_REDUCTION="twicecat-core:lib"
TIMELINE="twicecat-app:bridge twicecat-core:timeline twicecat-core:timeline_actions twicecat-core:timeline_live twicecat-core:timeline_items twicecat-core:threads"
# Accounts, rooms, media and notifications.
MATRIX="twicecat-core:login twicecat-core:oauth twicecat-core:log_hygiene twicecat-core:rooms twicecat-core:room_list twicecat-core:media twicecat-core:avatars twicecat-core:notifications twicecat-core:room_tags twicecat-core:spaces"
E2EE="twicecat-core:e2ee_devices twicecat-core:e2ee_identity twicecat-core:e2ee_recovery twicecat-core:e2ee_rooms twicecat-core:e2ee_verification"
CALLS="twicecat-core:call_signalling twicecat-core:call_sticky twicecat-core:call_ringing twicecat-core:call_video twicecat-core:call_media twicecat-core:call_log_hygiene twicecat-core:rtc_stack twicecat-core:cli twicecat-app:calls twicecat-core:call_sounds"
# Their ignored tests are all keyring/hardware_ ones (skipped) or none runs;
# ui_gallery's one writes PNGs for review and needs no homeserver; call_camera's
# need a PipeWire daemon and session manager, which the runners do not run (run
# by hand, as the video crate's PipeWire tests).
NOT_GROUPED="twicecat-core:livekit_link twicecat-core:call_settings twicecat-core:gpu_enhancement twicecat-core:login_policy twicecat-core:call_video_fallback twicecat-app:ui_gallery twicecat-core:call_camera"
# A test file that matches this joins a call, so it needs LiveKit and lk-jwt.
JOINS_A_CALL='JoinCall|twicecat_app::calls'

group_entries() {
    case $1 in
        noise-reduction) echo "$NOISE_REDUCTION" ;;
        timeline) echo "$TIMELINE" ;;
        matrix) echo "$MATRIX" ;;
        e2ee) echo "$E2EE" ;;
        calls) echo "$CALLS" ;;
        *) echo "unknown group: $1 (expected one of: $GROUP_NAMES)" >&2; return 2 ;;
    esac
}

group_stack() {
    case $1 in
        noise-reduction) echo none ;;
        timeline | matrix | e2ee) echo synapse ;;
        calls) echo full ;;
        *) echo "unknown group: $1 (expected one of: $GROUP_NAMES)" >&2; return 2 ;;
    esac
}

entry_file() {
    local pkg=${1%%:*} name=${1#*:}
    echo "crates/${pkg#twicecat-}/tests/$name.rs"
}

check() {
    cd "$(dirname "$0")/.."
    local all="" group failed=0 entry dup f pkg name
    for group in $GROUP_NAMES; do all="$all $(group_entries "$group")"; done
    for entry in $all; do
        dup=$(printf '%s\n' $all $NOT_GROUPED | grep -cxF "$entry")
        if [ "$dup" -gt 1 ]; then echo "listed twice: $entry" >&2; failed=1; fi
    done
    # run-integration-tests.sh selects a group's binaries by name in one cargo call
    # for both packages, so a test file name may exist in one package only.
    dup=$(ls crates/core/tests/*.rs crates/app/tests/*.rs | xargs -n1 basename | sort | uniq -d)
    if [ -n "$dup" ]; then echo "test file in both packages: $dup" >&2; failed=1; fi
    for f in crates/core/tests/*.rs crates/app/tests/*.rs; do
        grep -q '#\[ignore' "$f" || continue
        pkg=twicecat-$(basename "$(dirname "$(dirname "$f")")")
        name=$(basename "$f" .rs)
        if ! printf '%s\n' $all $NOT_GROUPED | grep -qxF "$pkg:$name"; then
            echo "in no group: $pkg:$name ($f)" >&2
            failed=1
        fi
    done
    for entry in $all $NOT_GROUPED; do
        pkg=${entry%%:*}
        name=${entry#*:}
        if [ "$name" = lib ]; then
            grep -rq '#\[ignore' "crates/${pkg#twicecat-}/src" || { echo "no ignored tests in $entry" >&2; failed=1; }
        else
            [ -f "$(entry_file "$entry")" ] || { echo "no such test file: $entry" >&2; failed=1; }
        fi
    done
    for group in $GROUP_NAMES; do
        [ "$(group_stack "$group")" = full ] && continue
        for entry in $(group_entries "$group"); do
            [ "${entry#*:}" = lib ] && continue
            f=$(entry_file "$entry")
            if [ -f "$f" ] && grep -qE "$JOINS_A_CALL" "$f"; then
                echo "joins a call but group $group starts no LiveKit: $entry" >&2
                failed=1
            fi
        done
    done
    grep -rq '#\[ignore' crates/core/src && ! printf '%s\n' $all | grep -qxF twicecat-core:lib \
        && { echo "in no group: twicecat-core:lib" >&2; failed=1; }
    [ "$failed" -eq 0 ] && echo "groups ok: $(printf '%s\n' $all | wc -l) binaries in $(echo $GROUP_NAMES | wc -w) groups"
    return "$failed"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
    case ${1:-} in
        --names) echo "$GROUP_NAMES" | tr ' ' '\n' ;;
        --list) group_entries "${2:?usage: --list GROUP}" | tr ' ' '\n' ;;
        --stack) group_stack "${2:?usage: --stack GROUP}" ;;
        --check) check ;;
        *) sed -n '2,/^set -/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 2 ;;
    esac
fi
