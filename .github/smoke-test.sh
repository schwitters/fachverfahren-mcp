#!/usr/bin/env bash
# Starts the release build and asks the question from step 2 of the tutorial.
set -euo pipefail

export FACHVERFAHREN_APPROVAL_LISTEN=127.0.0.1:8770
work=$(mktemp -d)
target/release/fachverfahren-server 2>"$work/server.log" &
server=$!
trap 'kill "$server" 2>/dev/null || true; cat "$work/server.log"' EXIT

# The only JSON block of the tutorial.
sed -n '/^```json$/,/^```$/p' doc/tutorial.md | sed '/^```/d' >"$work/request.json"

answer=$(curl --silent --show-error --fail --max-time 20 \
  --retry 20 --retry-delay 1 --retry-connrefused \
  --header "Content-Type: application/json" \
  --header "Accept: application/json, text/event-stream" \
  --data "@$work/request.json" http://127.0.0.1:8750/mcp)
echo "$answer"
grep --quiet '"status":"inputs_missing"' <<<"$answer"
grep --quiet 'Uhrzeit: 19:00 Uhr' <<<"$answer"
