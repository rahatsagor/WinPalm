#!/bin/bash
# Only narrow ordinary development runs with a known, complete diff.
set -euo pipefail
full() { echo "scope=full"; exit 0; }
[[ -z "${RELEASE_REF:-}" && "${BASE_SHA:-}" =~ ^[0-9a-f]{40}$ && "${HEAD_SHA:-}" =~ ^[0-9a-f]{40}$ ]] || full
case "${GITHUB_EVENT_NAME:-}" in
  push) [[ "${GITHUB_REF:-}" == refs/heads/main ]] || full; range="$BASE_SHA..$HEAD_SHA" ;;
  pull_request) range="$BASE_SHA...$HEAD_SHA" ;;
  *) full ;;
esac
files="$(mktemp)"
trap 'rm -f "$files"' EXIT
git diff --no-renames --name-only -z "$range" -- > "$files" || full
scope=
while IFS= read -r -d '' path; do
  case "$path" in
    README.md|CONTRIBUTING.md|SECURITY.md|docs/*|.github/ISSUE_TEMPLATE/*|.github/PULL_REQUEST_TEMPLATE* ) continue ;;
    web/src/lib/protocol.ts|web/src/lib/connection.ts|core/src/api.rs|core/src/protocol.rs|core/src/ffi.rs|core/src/session.rs|core/src/server.rs|windows/WinPalm/Services/CoreBridge.cs) full ;;
    web/src/*|web/test/*|web/public/*|web/index.html) component=web ;;
    windows/WinPalm/*.cs|windows/WinPalm.UpdateTests/*.cs) component=host ;;
    core/src/*.rs|core/examples/*.rs) component=core ;;
    *) full ;;
  esac
  [[ -z "$scope" || "$scope" == "$component" ]] || full
  scope=$component
done < "$files"
echo "scope=${scope:-full}"
