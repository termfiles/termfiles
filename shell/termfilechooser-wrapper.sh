#!/bin/sh
# termfiles as the file chooser of xdg-desktop-portal-termfilechooser: set
# this as `cmd` under `[filechooser]` in its config
# (~/.config/xdg-desktop-portal-termfilechooser/config).
#
# The portal runs it with five arguments:
#   1 multiple   1 if more than one may be chosen
#   2 directory  1 if folders are chosen
#   3 save       1 if a place to save to is chosen
#   4 path       where to start, or for a save the file suggested
#   5 out        the file to write the chosen paths to, a line each
# and a sixth, a debug level, which turns on tracing from 4.
#
# termfiles is a window of its own, so it needs no terminal to run in. It is
# looked for as $TERMFILES, or else on PATH.

set -eu

multiple=${1:-0}
directory=${2:-0}
save=${3:-0}
path=${4:-}
out=${5:-}

if [ "${6:-0}" -ge 4 ]; then
	set -x
fi

set -- pick --output "$out"
[ "$multiple" = 1 ] && set -- "$@" --multiple
[ "$directory" = 1 ] && set -- "$@" --directory
[ "$save" = 1 ] && set -- "$@" --save
[ -n "$path" ] && set -- "$@" "$path"

# Nothing chosen exits 1, with nothing written: the portal reads that as a
# cancel.
exec "${TERMFILES:-termfiles}" "$@"
