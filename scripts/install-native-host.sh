#!/usr/bin/env bash
set -euo pipefail

# Install or uninstall the Dolphin Download Manager Native Messaging host manifests
# for Chrome, Chromium, Brave, Edge, and Firefox on macOS and Linux.
#
# Usage:
#   ./scripts/install-native-host.sh [--chrome-id <EXT_ID>] [--firefox-id <ADDON_ID>] [--browser <LIST>]
#   ./scripts/install-native-host.sh --uninstall

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

export PATH="${HOME}/.cargo/bin:/opt/homebrew/bin:${PATH}"

find_host_binary() {
  if [[ -x "${REPO_ROOT}/target/release/ddm-native-host" ]]; then
    echo "${REPO_ROOT}/target/release/ddm-native-host"
    return 0
  fi
  if [[ -x "${REPO_ROOT}/target/debug/ddm-native-host" ]]; then
    echo "${REPO_ROOT}/target/debug/ddm-native-host"
    return 0
  fi
  if command -v ddm-native-host >/dev/null 2>&1; then
    command -v ddm-native-host
    return 0
  fi
  return 1
}

if ! HOST_BIN="$(find_host_binary)"; then
  echo "ddm-native-host binary not found; building release binary via cargo..."
  cargo build --release -p ddm-native-host --manifest-path "${REPO_ROOT}/Cargo.toml"
  HOST_BIN="${REPO_ROOT}/target/release/ddm-native-host"
fi

if [[ $# -gt 0 ]] && [[ "$1" == "--uninstall" ]]; then
  exec "${HOST_BIN}" "$@"
fi

exec "${HOST_BIN}" --install "$@"
