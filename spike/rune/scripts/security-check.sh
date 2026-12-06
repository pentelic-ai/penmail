#!/bin/zsh
# Opens the hostile sample in the reader twice, with a local beacon server listening:
#   1. protected (the real configuration)  -> shots/beacon-protected.log must be empty
#   2. control, PENMAIL_READER_UNSAFE=1     -> shots/beacon-control.log shows what would leak
# Needs Cua Driver (to click the list row) and a debug build.
set -e
cd "${0:A:h}/.."
BIN=./target/debug/penmail-spike
pkill -f "$BIN" 2>/dev/null || true
lsof -ti tcp:8765 | xargs kill 2>/dev/null || true
for mode in protected control; do
  LOG=$PWD/shots/beacon-$mode.log
  python3 scripts/beacon-server.py "$LOG" &
  SERVER=$!
  sleep 0.5
  if [[ $mode == control ]]; then export PENMAIL_READER_UNSAFE=1; else unset PENMAIL_READER_UNSAFE; fi
  PENMAIL_NO_OPEN=1 $BIN > "$PWD/shots/run-$mode.log" 2>&1 &
  APP=$!
  sleep 5
  scripts/drive.sh pick "Bank of Example" | grep '"value"' || true
  sleep 4
  kill $APP $SERVER 2>/dev/null || true
  wait $APP $SERVER 2>/dev/null || true
  echo "== $mode: $(wc -l < "$LOG" | tr -d ' ') beacon hits"
  cat "$LOG"
  grep "^reader:" "$PWD/shots/run-$mode.log" || true
done
