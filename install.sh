#!/usr/bin/env bash
# Build PingWall and install it for the current user (no root needed).
set -euo pipefail
cd "$(dirname "$0")"
cargo build --release
install -Dm755 target/release/pingwall "$HOME/.local/bin/pingwall"
install -Dm644 packaging/pingwall.desktop "$HOME/.local/share/applications/pingwall.desktop"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
echo "Installed: ~/.local/bin/pingwall (and a launcher in the app menu)."
