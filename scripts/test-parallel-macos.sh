#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

if [ "${1:-}" != --isolated-session ]; then
    echo "Run in a dedicated, logged-in macOS test desktop: $0 --isolated-session" >&2
    exit 2
fi

fixture=$(mktemp -d /private/tmp/rustomation-fixture.XXXXXXXX)
trap 'rm -rf "$fixture"' EXIT
xcrun swiftc -module-cache-path "$fixture/modules" \
    crates/rustomation/tests/fixtures/parallel_windows.swift -o "$fixture/windows"

RUSTOMATION_PARALLEL_FIXTURE="$fixture/windows" cargo test --locked -p rustomation \
    --bin rustomation-service desktop::parallel_test::background_routes_under_foreground_input \
    -- --ignored --exact --nocapture
