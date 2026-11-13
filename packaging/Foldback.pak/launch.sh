#!/bin/sh
# foldback: a sheet of paper that remembers every fold.
# NextUI runs this from Tools; the sheet and its archived drawings live in ./data.
DIR="$(dirname "$0")"
cd "$DIR" || exit 1
export FOLDBACK_DATA="$DIR/data"
# Buttons arrive through SDL's joystick API with NextUI's numbering.
export FOLDBACK_PAD=nextui
# NextUI draws through the system libSDL2; look where NextUI and stock firmware keep it.
export LD_LIBRARY_PATH="${SYSTEM_PATH:+$SYSTEM_PATH/lib:}/usr/trimui/lib:/usr/lib:$LD_LIBRARY_PATH"
./foldback > "$DIR/log.txt" 2>&1
