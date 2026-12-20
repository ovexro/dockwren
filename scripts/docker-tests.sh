#!/usr/bin/env bash
# The `#[ignore]` tests that need a real Docker daemon. `cargo test` skips them, so a change to the
# pasted-stack check, the compose runner or the orphan scan could pass check.sh without ever
# meeting real Compose. They create and remove only throwaway projects, volumes and networks and
# pull nothing. No Docker here (or no `docker compose`): says so and exits 0, never a silent pass.
# NOT run here on purpose: upstream::real_registries and upstream::pipeline_end_to_end (they
# talk to public registries). The apps power-schedule test needs the alpine image already
# pulled: it runs only when it is.
set -euo pipefail
cd "$(dirname "$0")/.."
if ! docker info >/dev/null 2>&1 || ! docker compose version >/dev/null 2>&1; then
    echo "docker-tests: SKIPPED (no reachable Docker daemon or docker compose here)"
    exit 0
fi
tests=(
    stack::tests::the_checked_model_is_the_model_that_runs
    stack::tests::real_docker_resolves_and_lints
    orphans::tests::scan_finds_and_rm_removes_a_throwaway_volume_and_network
)
if docker image inspect alpine:latest >/dev/null 2>&1; then
    tests+=(apps::power_docker_tests::schedule_stops_dependents_first_and_starts_needs_first)
fi
out="target/docker-tests.out"
mkdir -p target
if ! cargo test --quiet -- --ignored --exact "${tests[@]}" >"$out" 2>&1; then
    tail -40 "$out"
    echo "docker-tests: FAILED" >&2
    exit 1
fi
# --exact with a name that does not exist runs nothing and still exits 0: count what ran.
ran=$(grep -oE '[0-9]+ passed' "$out" | head -1 | grep -oE '[0-9]+' || echo 0)
if [ "$ran" -ne "${#tests[@]}" ]; then
    tail -20 "$out"
    echo "docker-tests: FAILED: expected ${#tests[@]} tests to run, $ran ran (renamed or removed?)" >&2
    exit 1
fi
echo "docker-tests: $ran real-Docker tests passed"
