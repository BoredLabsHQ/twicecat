# Evidence — Task 2: Enable sticky events (MSC4354) on the local Synapse
Commit: a2e6dfd
Environment: local docker stack via `scripts/stack.sh up -d --wait` (Synapse on 127.0.0.1:8008), test users from `scripts/create-test-users.sh`. Tests run with `CARGO_BUILD_JOBS=4`, `--test-threads=4`. No `twicecat_synapse-data` volume pre-existed, so an "existing volume" was simulated (see criterion 1). Stack removed with `scripts/stack.sh down -v` at the end.

## start.sh sets msc4354_enabled for a fresh volume and idempotently for an existing one; exactly one key; shellcheck passes
Status: PROVEN

```console
# fresh volume (first `up -d --wait`)
$ scripts/stack.sh exec -T synapse grep -c msc4354_enabled /data/homeserver.yaml
1
# simulate a pre-change volume: delete the line, count, restart synapse + netns sharers
$ scripts/stack.sh exec -T synapse sed -i '/^  msc4354_enabled:/d' /data/homeserver.yaml
$ scripts/stack.sh exec -T synapse grep -c msc4354_enabled /data/homeserver.yaml
0
$ scripts/stack.sh restart synapse livekit livekit-b lk-jwt lk-jwt-b
 Container twicecat-synapse-1 Restarting
 Container twicecat-synapse-1 Started
Error response from daemon: Cannot restart container 094aef...: cannot join network namespace of a non running container ...
$ scripts/stack.sh exec -T synapse grep -c msc4354_enabled /data/homeserver.yaml
1
# second restart (same netns errors for the sharers), then:
$ scripts/stack.sh exec -T synapse grep -c msc4354_enabled /data/homeserver.yaml
1
# after `up -d --force-recreate --wait` (volume kept)
$ scripts/stack.sh exec -T synapse grep -c msc4354_enabled /data/homeserver.yaml
1
$ docker run --rm -v "$PWD/dev/synapse:/mnt:ro" koalaman/shellcheck:stable -S error /mnt/start.sh; echo exit=$?
exit=0
$ docker run --rm -v "$PWD/dev/synapse:/mnt:ro" koalaman/shellcheck:stable /mnt/start.sh
In /mnt/start.sh line 12:
    chown "${UID:-991}:${GID:-991}" ...
           ^---------^ SC3028 (warning): In POSIX sh, UID is undefined.
exit=1
```
Fresh start yields 1; a volume without the key gets it back on start (0 -> 1); a repeated start stays 1. Shellcheck (image already local) reports only SC3028 warnings, which also occur on the pre-change script (2 occurrences at 124950304); no new findings, and none at error severity. Note: `restart` of the five services in one command printed netns errors for the sharing containers (their start order versus synapse), so the stack was brought back with `up -d --force-recreate --wait`; a restart of only synapse worked. The simulated old volume is not a true pre-change volume.

## /versions advertises org.matrix.msc4354 and supports_sticky_events() is true (ignored test)
Status: PROVEN

```console
$ curl -s localhost:8008/_matrix/client/versions | jq '.unstable_features["org.matrix.msc4354"]'
true
$ CARGO_BUILD_JOBS=4 cargo test -p twicecat-core --test rtc_stack -- --ignored --test-threads=4
running 5 tests
test homeserver_advertises_sticky_events ... ok
...
test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.24s
```
The server advertises the flag and the test (which also asserts `supports_sticky_events()` on a logged-in client) passes.

## Sticky delayed event returns delay_id and Restart succeeds (ignored test)
Status: PROVEN

```console
test sticky_delayed_event_can_be_restarted ... ok
```
Same run as above (all 5 rtc_stack tests passed, including the 3 existing ones). An earlier run had one failure (`openid_token_buys_a_livekit_jwt_that_connects`, connection reset from lk-jwt) caused by the partially failed restart above; after `--force-recreate` it passed.

## The gate passes
Status: NOT PROVEN (clippy and the full workspace test run skipped because of the load limit)

```console
$ cargo fmt --all -- --check; echo fmt=$?
fmt=0
```
Only fmt was checked.

## Commit `feat(dev): enable sticky events (MSC4354) on the local Synapse`, `Step: rtc2.2`
Status: PROVEN

```console
$ git log -1 --format=%s a2e6dfd; git log -1 --format=%B a2e6dfd | grep Step
feat(dev): enable sticky events (MSC4354) on the local Synapse
Step: rtc2.2
```
