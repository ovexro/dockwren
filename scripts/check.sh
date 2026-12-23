#!/usr/bin/env bash
# Everything that must be green before a commit is pushed or a tag is made. Stops at the first failure.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --check
python3 -I -B scripts/test_image_updates.py -q
cargo clippy --all-targets -- -D warnings
# Tests must clean up after themselves (src/testdir.rs): a run may not add a dockwren-* or dw-* folder to the temp dir.
tmp_before=$(find "${TMPDIR:-/tmp}" -maxdepth 1 \( -name 'dockwren-*' -o -name 'dw-*' \) | sort)
cargo test --quiet
tmp_after=$(find "${TMPDIR:-/tmp}" -maxdepth 1 \( -name 'dockwren-*' -o -name 'dw-*' \) | sort)
leaked=$(comm -13 <(echo "$tmp_before") <(echo "$tmp_after"))
if [ -n "$leaked" ]; then
  echo "check: cargo test left folders behind (use crate::testdir::TestDir):" >&2
  echo "$leaked" >&2
  exit 1
fi
gitleaks detect --no-banner >/dev/null
scripts/docs-check.sh >/dev/null
scripts/docker-tests.sh
echo "check: all green"
