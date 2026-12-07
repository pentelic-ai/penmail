#!/bin/zsh
# Penmail delivery latency probe harness (DESIGN.md §7.2, Package I2).
#
# Use ONLY against dev-tenant / test mailboxes (never a real personal or work mailbox).
# Every penmail run launched here uses PENMAIL_KEYCHAIN=memory and a scratch PENMAIL_DATA_DIR
# so the host macOS Keychain is never touched.
#
# Subcommands:
#   scripts/latency-probe.sh send --to <test-addr> --via resend|graph \
#       [--from <sender>] [--count 30] [--min-gap 20] [--max-gap 40] [--sent-log <path>]
#   scripts/latency-probe.sh analyze <latency.jsonl> [--json]
#   scripts/latency-probe.sh launch <penmail-debug-bin> --log <latency.jsonl> [--data-dir <dir>]
set -euo pipefail

usage() {
  cat <<'EOF'
Usage:
  scripts/latency-probe.sh send --to <test-mailbox> --via resend|graph [options]
    --to <addr>        Test recipient address (required; test mailboxes only)
    --via <provider>   Sender channel: resend (uses RESEND_API_KEY) or graph (uses GRAPH_ACCESS_TOKEN)
    --from <addr>      Sender address (required for --via resend)
    --count <n>        Number of probe messages (default: 30)
    --min-gap <secs>   Minimum gap between sends in seconds (default: 20)
    --max-gap <secs>   Maximum gap between sends in seconds (default: 40)
    --sent-log <path>  Optional JSONL path recording send timestamps and tags

  scripts/latency-probe.sh analyze <latency.jsonl> [--json]
    Computes count, min, p50, p95, max for:
      - t_banner_posted - t_accepted  (MX receipt to banner)
      - t_banner_posted - t_send      (sender send to banner)
      - t_banner_posted - t_delta     (delta return to banner)
      - t_delta - t_ring              (doorbell ring to delta return)

  scripts/latency-probe.sh launch <penmail-debug-bin> --log <latency.jsonl> [--data-dir <dir>]
    Starts a debug penmail binary with PENMAIL_KEYCHAIN=memory, a scratch PENMAIL_DATA_DIR,
    and PENMAIL_LATENCY_LOG=<latency.jsonl>.
EOF
}

if (( $# < 1 )); then
  usage >&2
  exit 2
fi

SUBCMD="$1"
shift

case "$SUBCMD" in
  send)
    TO=""
    VIA=""
    FROM=""
    COUNT=30
    MIN_GAP=20
    MAX_GAP=40
    SENT_LOG=""
    while (( $# > 0 )); do
      case "$1" in
        --to) TO="$2"; shift 2 ;;
        --via) VIA="$2"; shift 2 ;;
        --from) FROM="$2"; shift 2 ;;
        --count) COUNT="$2"; shift 2 ;;
        --min-gap) MIN_GAP="$2"; shift 2 ;;
        --max-gap) MAX_GAP="$2"; shift 2 ;;
        --sent-log) SENT_LOG="$2"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
      esac
    done
    if [[ -z "$TO" || -z "$VIA" ]]; then
      echo "error: --to and --via are required" >&2
      exit 2
    fi
    if [[ "$VIA" == "resend" && ( -z "${RESEND_API_KEY:-}" || -z "$FROM" ) ]]; then
      echo "error: --via resend requires RESEND_API_KEY env var and --from <addr>" >&2
      exit 2
    fi
    if [[ "$VIA" == "graph" && -z "${GRAPH_ACCESS_TOKEN:-}" ]]; then
      echo "error: --via graph requires GRAPH_ACCESS_TOKEN env var" >&2
      exit 2
    fi

    echo "Sending $COUNT latency probes to test mailbox $TO via $VIA (gap ${MIN_GAP}-${MAX_GAP}s)..."
    for (( i = 1; i <= COUNT; i++ )); do
      UUID=$(uuidgen | tr '[:upper:]' '[:lower:]')
      T_SEND_MS=$(python3 -c 'import time; print(int(time.time() * 1000))')
      SUBJECT="[pm-latency $UUID $T_SEND_MS]"
      if [[ "$VIA" == "resend" ]]; then
        PAYLOAD=$(python3 -c 'import json, sys; print(json.dumps({"from": sys.argv[1], "to": [sys.argv[2]], "subject": sys.argv[3], "text": "Penmail delivery latency probe."}))' "$FROM" "$TO" "$SUBJECT")
        curl -fsS -X POST "https://api.resend.com/emails" \
          -H "Authorization: Bearer $RESEND_API_KEY" \
          -H "Content-Type: application/json" \
          -d "$PAYLOAD" >/dev/null
      elif [[ "$VIA" == "graph" ]]; then
        PAYLOAD=$(python3 -c 'import json, sys; print(json.dumps({"message": {"subject": sys.argv[2], "body": {"contentType": "Text", "content": "Penmail delivery latency probe."}, "toRecipients": [{"emailAddress": {"address": sys.argv[1]}}]}, "saveToSentItems": False}))' "$TO" "$SUBJECT")
        curl -fsS -X POST "https://graph.microsoft.com/v1.0/me/sendMail" \
          -H "Authorization: Bearer $GRAPH_ACCESS_TOKEN" \
          -H "Content-Type: application/json" \
          -d "$PAYLOAD" >/dev/null
      else
        echo "error: unsupported --via '$VIA' (expected resend or graph)" >&2
        exit 2
      fi
      echo "[$i/$COUNT] sent tag=$UUID t_send_ms=$T_SEND_MS"
      if [[ -n "$SENT_LOG" ]]; then
        printf '{"event":"sent","tag":"%s","t_send_ms":%s,"via":"%s"}\n' "$UUID" "$T_SEND_MS" "$VIA" >> "$SENT_LOG"
      fi
      if (( i < COUNT )); then
        GAP=$(python3 -c 'import random, sys; lo, hi = int(sys.argv[1]), int(sys.argv[2]); print(random.randint(lo, max(lo, hi)))' "$MIN_GAP" "$MAX_GAP")
        sleep "$GAP"
      fi
    done
    ;;

  analyze)
    if (( $# < 1 )); then
      echo "error: analyze requires <latency.jsonl>" >&2
      exit 2
    fi
    LOG_FILE="$1"
    shift
    AS_JSON=0
    while (( $# > 0 )); do
      case "$1" in
        --json) AS_JSON=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
      esac
    done
    python3 - "$LOG_FILE" "$AS_JSON" <<'PY'
import json
import math
import sys

path = sys.argv[1]
as_json = sys.argv[2] == "1"

deltas = {}
banners = {}
with open(path, "r", encoding="utf-8") as f:
    for line in f:
        line = line.strip()
        if not line:
            continue
        rec = json.loads(line)
        tag = rec.get("tag")
        if not tag:
            continue
        ev = rec.get("event")
        if ev == "delta":
            deltas.setdefault(tag, rec)
        elif ev == "banner":
            banners.setdefault(tag, rec)

def percentile(vals, p):
    if not vals:
        return None
    s = sorted(vals)
    idx = (len(s) - 1) * p
    lo = math.floor(idx)
    hi = math.ceil(idx)
    if lo == hi:
        return s[lo]
    return s[lo] + (s[hi] - s[lo]) * (idx - lo)

def stats(vals):
    if not vals:
        return {"count": 0, "min_s": None, "p50_s": None, "p95_s": None, "max_s": None}
    return {
        "count": len(vals),
        "min_s": round(min(vals) / 1000.0, 3),
        "p50_s": round(percentile(vals, 0.50) / 1000.0, 3),
        "p95_s": round(percentile(vals, 0.95) / 1000.0, 3),
        "max_s": round(max(vals) / 1000.0, 3),
    }

banner_minus_accepted = []
banner_minus_send = []
banner_minus_delta = []
delta_minus_ring = []

for tag, b in banners.items():
    d = deltas.get(tag, {})
    tb = b.get("t_banner_posted_ms")
    ta = b.get("t_accepted_ms") if b.get("t_accepted_ms") is not None else d.get("t_accepted_ms")
    ts = b.get("t_send_ms") if b.get("t_send_ms") is not None else d.get("t_send_ms")
    td = b.get("t_delta_returned_ms") if b.get("t_delta_returned_ms") is not None else d.get("t_delta_returned_ms")
    tr = b.get("t_ring_ms") if b.get("t_ring_ms") is not None else d.get("t_ring_ms")
    if tb is not None and ta is not None:
        banner_minus_accepted.append(max(0, tb - ta))
    if tb is not None and ts is not None:
        banner_minus_send.append(max(0, tb - ts))
    if tb is not None and td is not None:
        banner_minus_delta.append(max(0, tb - td))
    if td is not None and tr is not None:
        delta_minus_ring.append(max(0, td - tr))

report = {
    "probes_logged": len(banners),
    "banner_minus_accepted": stats(banner_minus_accepted),
    "banner_minus_send": stats(banner_minus_send),
    "banner_minus_delta": stats(banner_minus_delta),
    "delta_minus_ring": stats(delta_minus_ring),
}

if as_json:
    print(json.dumps(report, indent=2))
else:
    print(f"Penmail latency probe summary ({report['probes_logged']} banners):")
    for label, key in [
        ("t_banner - t_accepted (MX -> banner)", "banner_minus_accepted"),
        ("t_banner - t_send     (send -> banner)", "banner_minus_send"),
        ("t_banner - t_delta    (delta -> banner)", "banner_minus_delta"),
        ("t_delta  - t_ring     (ring -> delta)", "delta_minus_ring"),
    ]:
        st = report[key]
        if st["count"] == 0:
            print(f"  {label}: no samples")
        else:
            print(
                f"  {label}: n={st['count']}  min={st['min_s']:.3f}s  "
                f"p50={st['p50_s']:.3f}s  p95={st['p95_s']:.3f}s  max={st['max_s']:.3f}s"
            )
PY
    ;;

  launch)
    if (( $# < 1 )); then
      echo "error: launch requires <penmail-debug-bin>" >&2
      exit 2
    fi
    BIN="$1"
    shift
    LOG_FILE=""
    DATA_DIR=""
    while (( $# > 0 )); do
      case "$1" in
        --log) LOG_FILE="$2"; shift 2 ;;
        --data-dir) DATA_DIR="$2"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
      esac
    done
    if [[ -z "$LOG_FILE" ]]; then
      echo "error: --log <latency.jsonl> is required" >&2
      exit 2
    fi
    if [[ -z "$DATA_DIR" ]]; then
      BASE="${TMPDIR:-/tmp}"
      DATA_DIR=$(mktemp -d "${BASE%/}/penmail-latency-probe.XXXXXX")
    fi
    mkdir -p "$DATA_DIR"
    echo "Launching $BIN with PENMAIL_KEYCHAIN=memory PENMAIL_DATA_DIR=$DATA_DIR PENMAIL_LATENCY_LOG=$LOG_FILE"
    exec env PENMAIL_KEYCHAIN=memory PENMAIL_DATA_DIR="$DATA_DIR" PENMAIL_LATENCY_LOG="$LOG_FILE" "$BIN"
    ;;

  -h|--help)
    usage
    ;;

  *)
    echo "unknown subcommand: $SUBCMD" >&2
    usage >&2
    exit 2
    ;;
esac
