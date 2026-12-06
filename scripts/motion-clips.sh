#!/bin/zsh
# Records the key animations headless (Rune's virtual clock, sample data) into docs/motion/ as
# MP4s (plus a GIF where it stays small), for comparing against the Doop motion frames. Needs
# ffmpeg.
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
  env "$@" $APP --scene "$scene" --size 1440x900 --scale 2 --script "$TMP/$name.json" ${=${(M)@:#PENMAIL_CLIP_ARGS=*}#PENMAIL_CLIP_ARGS=} \
    --fps 60 --duration "$secs" --video "$TMP/$name.mp4" >/dev/null 2>&1
  local c=(${(s:,:)crop})
  local vf="crop=$((c[3]*2)):$((c[4]*2)):$((c[1]*2)):$((c[2]*2)),scale=iw/2:-2:flags=lanczos"
  # An MP4 for every clip (small; Quick Look and GitHub play it), and a GIF too when it stays
  # small (flat UI with little full-frame fading).
  ffmpeg -loglevel error -y -i "$TMP/$name.mp4" -vf "$vf" -c:v libx264 -crf 24 -preset slow -pix_fmt yuv420p -movflags +faststart -an "$OUT/$name.mp4"
  ffmpeg -loglevel error -y -i "$TMP/$name.mp4" \
    -vf "$vf,fps=30,split[a][b];[a]palettegen=max_colors=96:stats_mode=diff[p];[b][p]paletteuse=dither=none:diff_mode=rectangle" \
    "$TMP/$name.gif"
  if (( $(stat -f %z "$TMP/$name.gif") <= 600000 )); then
    mv "$TMP/$name.gif" "$OUT/$name.gif"
  else
    rm -f "$OUT/$name.gif"
  fi
  echo "$OUT/$name.mp4"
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
clip palette inbox 1.4 260,0,920,560 '[{"t":0.3,"type":"key","name":"k","cmd":true},{"t":0.95,"type":"key","name":"Escape"}]'
clip palette-reduced inbox 1.4 260,0,920,560 '[{"t":0.3,"type":"key","name":"k","cmd":true},{"t":0.95,"type":"key","name":"Escape"}]' PENMAIL_REDUCE_MOTION=1
clip sidebar inbox 1.8 0,0,900,300 '[{"t":0.3,"type":"tap","key":"toggle-sidebar"},{"t":1.1,"type":"tap","key":"toggle-sidebar"}]'
clip thread inbox 1.4 640,38,800,360 '[{"t":0.3,"type":"key","name":"j"},{"t":0.8,"type":"key","name":"j"}]'
clip compose inbox 1.0 300,40,840,640 '[{"t":0.3,"type":"key","name":"c"}]'
clip send inbox 2.0 260,40,920,860 '[{"t":0.3,"type":"key","name":"r"},{"t":0.9,"type":"key","name":"Enter","cmd":true}]'
clip undo-send inbox 2.6 260,40,920,860 '[{"t":0.3,"type":"key","name":"r"},{"t":0.9,"type":"key","name":"Enter","cmd":true},{"t":1.7,"type":"key","name":"z"}]'
clip from-roll reply-from 1.2 430,100,560,240 '[{"t":0.3,"type":"key","name":"2"}]'
clip new-mail inbox 1.4 240,38,400,420 '[{"t":0.3,"type":"key","name":"F12"}]'
clip unread-count inbox 1.6 240,38,400,120 '[{"t":0.3,"type":"key","name":"u"},{"t":0.9,"type":"key","name":"u"}]'
clip toggle settings-privacy 1.4 880,200,440,80 '[{"t":0.3,"type":"tap","key":"crash-toggle"},{"t":0.9,"type":"tap","key":"crash-toggle"}]'
clip copy encryption-setup 2.6 270,430,560,310 '[{"t":0.3,"type":"tap","key":"copy-key"},{"t":0.5,"type":"tap","key":"saved-check"}]'
clip connected inbox 2.6 0,230,240,130 '[{"t":0.3,"type":"key","name":"F11"}]'
clip onboarding-hero onboarding-welcome 4.0 250,290,940,370 '[]'
clip onboarding-converge onboarding-accounts 1.6 300,240,840,300 '[]'
clip onboarding-hero-light onboarding-welcome 4.0 250,290,940,370 '[]' PENMAIL_CLIP_ARGS="--theme light"
rm -rf "$TMP"
