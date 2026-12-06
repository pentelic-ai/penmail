#!/bin/zsh
# Drives the running spike through Cua Driver (accessibility + window capture), since this shell
# has no Screen Recording grant for `screencapture -l`. Each subcommand prints JSON.
#
#   scripts/drive.sh pick "Bank of Example"          # click the list row whose AX label contains this
#   scripts/drive.sh shot shots/x.png                # capture the Mail window to a PNG
#   scripts/drive.sh tree "query"                    # AX tree (optionally filtered)
#   scripts/drive.sh key "tab"                       # press a key in the Mail window (background)
set -e
PID=$(pgrep -f 'penmail-spike' | head -1)
OUT=$2; [[ "$OUT" = /* ]] || OUT="$PWD/$OUT"
WIN=$(cua-driver call list_windows "{\"pid\":$PID}" | python3 -c "import json,sys;print([w['window_id'] for w in json.load(sys.stdin)['windows'] if w['title']=='${WINDOW_TITLE:-Penmail Spike}'][0])")
case "$1" in
  pick)
    cua-driver call run_script "{\"script\":$(python3 -c "import json,sys;print(json.dumps('''
const app = await cua.getApp({pid: $PID, windowId: $WIN});
await app.getState({include_screenshot: false, max_elements: 50});
const rows = await app.query({role: \"group\", name: \"$2\"});
if (!rows.length) return \"no row\";
await app.click(rows[0].element_token);
return rows[0].label;'''))")}" ;;
  shot)
    cua-driver call get_window_state "{\"pid\":$PID,\"window_id\":$WIN,\"screenshot_out_file\":\"$OUT\",\"max_elements\":1}" | python3 -c "import json,sys;d=json.load(sys.stdin);print(d.get('screenshot_file_path'), d.get('window_bounds'))" ;;
  tree)
    cua-driver call get_window_state "{\"pid\":$PID,\"window_id\":$WIN,\"include_screenshot\":false,\"max_elements\":800,\"max_depth\":60${2:+,\"query\":\"$2\"}}" | python3 -c "import json,sys;print(json.load(sys.stdin)['tree_markdown'])" ;;
  key)
    cua-driver call press_key "{\"pid\":$PID,\"window_id\":$WIN,\"key\":\"$2\"}" ;;
  *) echo "usage: $0 pick|shot|tree|key ..." ;;
esac
