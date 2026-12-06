#!/bin/zsh
# Records the key animations headless (Rune's virtual clock, sample data) into docs/motion/ as
# GIFs, for comparing against the Doop motion frames. Needs ffmpeg.
#
#   scripts/motion-clips.sh            # every clip
#   scripts/motion-clips.sh archive    # one clip by name
set -euo pipefail
cd "${0:A:h}/.."
cargo build -p penmail
OUT=docs/motion
TMP=$(mktemp -d)
mkdir -p "$OUT"
APP=./target/debug/penmail

# clip NAME SCENE SECONDS CROP SCRIPT_JSON [ENV...]: CROP is x,y,w,h in points.
clip() {
  local name=$1 scene=$2 secs=$3 crop=$4 script=$5
  shift 5
  [[ -n "${ONLY:-}" && "$ONLY" != "$name" ]] && return 0
  print -r -- "$script" > "$TMP/$name.json"
  env "$@" $APP --scene "$scene" --size 1440x900 --scale 2 --script "$TMP/$name.json" \
    --fps 60 --duration "$secs" --video "$TMP/$name.mp4" >/dev/null 2>&1
  local c=(${(s:,:)crop})
  ffmpeg -loglevel error -y -i "$TMP/$name.mp4" \
    -vf "crop=$((c[3]*2)):$((c[4]*2)):$((c[1]*2)):$((c[2]*2)),fps=30,scale=iw/2:-1:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=none" \
    "$OUT/$name.gif"
  echo "$OUT/$name.gif"
}

ONLY=${1:-}
clip loader waiting 2.0 400,236,640,250 '[]'
clip loader-reduced waiting 1.0 400,236,640,250 '[]' PENMAIL_REDUCE_MOTION=1
clip archive inbox 1.6 240,38,560,520 '[{"t":0.4,"type":"key","name":"e"}]'
clip archive-undo inbox 2.2 240,38,560,862 '[{"t":0.4,"type":"key","name":"e"},{"t":1.3,"type":"key","name":"z"}]'
clip star inbox 1.4 1100,0,340,180 '[{"t":0.4,"type":"key","name":"s"},{"t":1.1,"type":"key","name":"s"}]'
clip read-unread inbox 1.6 240,130,400,120 '[{"t":0.4,"type":"key","name":"u"},{"t":1.0,"type":"key","name":"u"}]'
clip snooze inbox 2.0 240,0,1100,400 '[{"t":0.3,"type":"key","name":"h"},{"t":0.9,"type":"key","name":"1"}]'
clip jk inbox 1.8 240,130,400,420 '[{"t":0.3,"type":"key","name":"j"},{"t":0.7,"type":"key","name":"j"},{"t":1.1,"type":"key","name":"k"}]'
clip archive-reduced inbox 1.6 240,38,560,520 '[{"t":0.4,"type":"key","name":"e"}]' PENMAIL_REDUCE_MOTION=1
rm -rf "$TMP"
