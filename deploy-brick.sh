#!/bin/sh
# Build foldback for the TrimUI Brick and install it as a NextUI tool.
# Needs: rustup target aarch64-unknown-linux-gnu, zig, cargo-zigbuild, `ssh brick`.
set -eu
cd "$(dirname "$0")"
TARGET=aarch64-unknown-linux-gnu
PAK=/mnt/SDCARD/Tools/tg5040/Foldback.pak
cargo zigbuild --release --target "$TARGET.2.17"
BIN="target/$TARGET/release/foldback"
ssh -o ConnectTimeout=6 brick true 2>/dev/null || {
    echo "brick is not answering (asleep? raise the sleep timeout in NextUI settings)" >&2
    exit 1
}
ssh brick "mkdir -p '$PAK'"
scp -q packaging/Foldback.pak/launch.sh "$BIN" "brick:$PAK/"
local_sum=$(md5 -q "$BIN" 2>/dev/null || md5sum "$BIN" | cut -d' ' -f1)
remote_sum=$(ssh brick "md5sum '$PAK/foldback'" | cut -d' ' -f1)
if [ "$local_sum" != "$remote_sum" ]; then
    echo "checksum mismatch after copy: $local_sum vs $remote_sum" >&2
    exit 1
fi
echo "installed $PAK ($local_sum)"
ssh brick "ls /usr/lib/libSDL2-2.0.so.0 /usr/trimui/lib/libSDL2-2.0.so.0 2>/dev/null" || echo "warning: libSDL2 not found in the usual places; check $PAK/log.txt after a run" >&2
