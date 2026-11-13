#!/bin/sh
# Build foldback for the TrimUI Brick and install it as a NextUI tool.
# Usage: ./deploy-brick.sh [ssh-host]   (default: $BRICK_HOST, else "brick")
# Needs: rustup target aarch64-unknown-linux-gnu, zig, cargo-zigbuild, and ssh
# access to the Brick as root (an ssh config entry for the host is easiest).
set -eu
HOST="${1:-${BRICK_HOST:-brick}}"
cd "$(dirname "$0")"
TARGET=aarch64-unknown-linux-gnu
PAK=/mnt/SDCARD/Tools/tg5040/Foldback.pak
cargo zigbuild --release --target "$TARGET.2.17"
BIN="target/$TARGET/release/foldback"
ssh -o ConnectTimeout=6 "$HOST" true 2>/dev/null || {
    echo "$HOST is not answering (asleep? raise the sleep timeout in NextUI settings)" >&2
    exit 1
}
ssh "$HOST" "mkdir -p '$PAK'"
scp -q packaging/Foldback.pak/launch.sh "$BIN" "$HOST:$PAK/"
local_sum=$(md5 -q "$BIN" 2>/dev/null || md5sum "$BIN" | cut -d' ' -f1)
remote_sum=$(ssh "$HOST" "md5sum '$PAK/foldback'" | cut -d' ' -f1)
if [ "$local_sum" != "$remote_sum" ]; then
    echo "checksum mismatch after copy: $local_sum vs $remote_sum" >&2
    exit 1
fi
echo "installed $PAK ($local_sum)"
ssh "$HOST" "ls /usr/lib/libSDL2-2.0.so.0 /usr/trimui/lib/libSDL2-2.0.so.0 2>/dev/null" || echo "warning: libSDL2 not found in the usual places; check $PAK/log.txt after a run" >&2
