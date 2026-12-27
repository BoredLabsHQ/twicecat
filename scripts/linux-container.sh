#!/usr/bin/env bash
# Lints, builds and tests the Linux code in a container (dev/linux-test), from
# any machine with Docker: the PipeWire, X11 and evdev code is compiled on
# Linux only.
#
# Usage:
#   scripts/linux-container.sh lint             clippy and check, as the lint job of CI
#   scripts/linux-container.sh test             the unit and doc tests, as the test job
#   scripts/linux-container.sh capture          the audio, screen and camera tests that need a
#                                               PipeWire daemon or an X server; starts the
#                                               local stack, as one of them joins a call
#   scripts/linux-container.sh integration G    a homeserver test group (scripts/integration-groups.sh
#                                               --names); starts the local stack
#   scripts/linux-container.sh run CMD...       any command, in the copy of the repository
#   scripts/linux-container.sh clean            removes the image and its volumes (about 20 GB)
#
# The working tree is copied into a volume with its uncommitted and new files
# (not the ignored ones), so the container never writes to it and a CRLF
# checkout does not matter. The build output and downloads are in a second
# volume. Env: CARGO_BUILD_JOBS (default 6; a job can take 2 GB of memory).
# The tests of real hardware (hardware_, a GPU) cannot run here.
set -euo pipefail
cd "$(dirname "$0")/.."
image=twicecat-linux-test
source_volume=twicecat-linux-source
home_volume=twicecat-linux-home

usage() { sed -n '2,/^set -/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 2; }

# Git Bash would rewrite the container's paths as Windows ones.
docker_run() {
    MSYS_NO_PATHCONV=1 docker run --rm --init -v "$source_volume:/work" -v "$home_volume:/home/dev" "$@"
}

# A tar of the working tree as Git would commit it. The index and the objects it
# writes are temporary: the repository's own are left alone.
working_tree() {
    local scratch objects tree
    scratch=$(mktemp -d)
    objects=$(cd "$(git rev-parse --git-common-dir)/objects" && pwd)
    if command -v cygpath >/dev/null; then
        scratch=$(cygpath -m "$scratch")
        objects=$(cygpath -m "$objects")
    fi
    cp "$(git rev-parse --git-path index)" "$scratch/index"
    mkdir "$scratch/objects"
    (
        export GIT_INDEX_FILE="$scratch/index" GIT_OBJECT_DIRECTORY="$scratch/objects"
        export GIT_ALTERNATE_OBJECT_DIRECTORIES="$objects"
        git add -A 2>/dev/null
        tree=$(git write-tree)
        git -c core.autocrlf=false archive "$tree"
    )
    rm -rf "$scratch"
}

# --checksum and --no-times: only changed files get a new time, so cargo builds
# only what changed. The fetch scripts link their downloads into the two kept
# directories.
copy_source() {
    # shellcheck disable=SC2016 # expanded in the container
    working_tree | docker_run -i "$image" bash -euc '
        mkdir /tmp/new && tar -x -C /tmp/new
        rsync -rlp --checksum --delete --filter="P /dev/libwebrtc/*" --filter="P /dev/cuda/*" /tmp/new/ /work/'
}

# The pinned downloads print where they are; cargo needs both to build.
in_container() {
    # shellcheck disable=SC2016 # expanded in the container
    docker_run "${docker_args[@]}" -e CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-6}" -e CARGO_INCREMENTAL=0 \
        -e CARGO_PROFILE_DEV_DEBUG=line-tables-only "$image" bash -euo pipefail -c '
        LK_CUSTOM_WEBRTC=$(scripts/fetch-libwebrtc.sh)
        export LK_CUSTOM_WEBRTC
        if [ "$(uname -m)" = x86_64 ]; then
            CUDA_HOME=$(scripts/fetch-cuda-headers.sh)
            export CUDA_HOME
        fi
        '"$1" bash "${@:2}"
}

# Starts the services ($1: none, synapse or full) and joins their network:
# there 127.0.0.1 is the stack, as the tests require. Needs its default ports.
start_stack() {
    local services=()
    [ "$1" != none ] || return 0
    [ "$1" = full ] || services=("$1")
    scripts/stack.sh up -d --wait ${services[@]+"${services[@]}"}
    docker_args=(--network "container:$(scripts/stack.sh ps -q synapse)")
}

docker_args=()
command=${1:-}
case $command in
    lint | test) [ $# -eq 1 ] || usage ;;
    capture)
        [ $# -eq 1 ] || usage
        stack=full
        ;;
    integration)
        [ $# -eq 2 ] || usage
        group=$2
        stack=$(scripts/integration-groups.sh --stack "$group")
        ;;
    run) [ $# -ge 2 ] || usage; shift ;;
    clean)
        docker volume rm -f "$source_volume" "$home_volume"
        docker image rm -f "$image"
        exit 0
        ;;
    *) usage ;;
esac

docker build -q -t "$image" dev/linux-test >/dev/null
copy_source
case $command in
    lint)
        in_container '
            cargo fmt --all --check
            cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
            cargo check --workspace --lib --bins --locked'
        ;;
    test)
        in_container '
            cargo test --workspace --locked $(scripts/unit-test-targets.sh) -- --skip perf_
            cargo test --workspace --locked --doc -- --skip perf_'
        ;;
    capture)
        start_stack "$stack"
        in_container '
            scripts/create-test-users.sh
            desktop-session cargo test --locked -p twicecat-audio --test pipewire -- --ignored --test-threads=1
            desktop-session cargo test --locked -p twicecat-video --lib -- --ignored --test-threads=1
            desktop-session cargo test --locked -p twicecat-core --test call_camera -- --ignored'
        ;;
    integration)
        start_stack "$stack"
        # shellcheck disable=SC2016 # expanded in the container
        in_container '
            scripts/fetch-models.sh >/dev/null
            [ "$2" = none ] || scripts/create-test-users.sh
            scripts/run-integration-tests.sh --group "$1"' "$group" "$stack"
        ;;
    run) in_container '"$@"' "$@" ;;
esac
