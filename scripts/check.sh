#!/bin/zsh
# Penmail's CI gate. It runs on this Mac only: Penmail uses no hosted CI.
#
#   scripts/check.sh             # Rune pins, contrast, fmt, clippy -D warnings, tests
#   scripts/check.sh --release   # ... then scripts/bundle.sh (pass more bundle flags after it,
#                                #     e.g. --release --dev --notarize --dist)
#
# Writes .local-ci/<UTC timestamp>-<short sha>/summary.json (sha, branch, dirty flag, each
# command with pass/fail and seconds) plus a log per step, and prints the summary path.
# Exits non-zero when any step fails. scripts/install-hooks.sh runs it before every push.
set -uo pipefail
zmodload zsh/datetime
cd "${0:A:h}/.."

RELEASE=0
BUNDLE_ARGS=()
for arg in "$@"; do
  case "$arg" in
    --release) RELEASE=1 ;;
    *) BUNDLE_ARGS+=("$arg") ;;
  esac
done

SHA=$(git rev-parse HEAD)
SHORT=$(git rev-parse --short HEAD)
BRANCH=$(git rev-parse --abbrev-ref HEAD)
DIRTY=false
[[ -n "$(git status --porcelain --untracked-files=no)" ]] && DIRTY=true
STAMP=$(date -u +%Y%m%dT%H%M%SZ)
OUT=".local-ci/$STAMP-$SHORT"
mkdir -p "$OUT"

# Tests never touch the person's Keychain.
export PENMAIL_KEYCHAIN=memory
export CARGO_TERM_COLOR=never

STEPS_TSV="$OUT/steps.tsv"
: > "$STEPS_TSV"
FAILED=0
START_ALL=$EPOCHSECONDS

fmt_dur() {
  local -F secs=$1
  if (( secs >= 60.0 )); then
    local whole=$(printf '%.0f' "$secs")
    printf '%dm %ds' $(( whole / 60 )) $(( whole % 60 ))
  else
    printf '%.1fs' "$secs"
  fi
}

run_step() {
  local name=$1; shift
  local cmd="$*"
  local log="$OUT/$name.log"
  local t0=$EPOCHREALTIME
  printf '%-10s %s ... ' "$name" "$cmd"
  if eval "$cmd" >"$log" 2>&1; then
    local secs=$(printf '%.1f' $(( EPOCHREALTIME - t0 )))
    local ok=true; echo "ok ($(fmt_dur "$secs"))"
  else
    local secs=$(printf '%.1f' $(( EPOCHREALTIME - t0 )))
    local ok=false; FAILED=1; echo "FAILED ($(fmt_dur "$secs"), see $log)"
  fi
  # Tab-separated; commands contain no tabs.
  printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$cmd" "$ok" "$secs" "$log" >> "$STEPS_TSV"
}

run_step rune-pins 'git show HEAD:Cargo.toml >/dev/null && rev=$(grep -m1 -o "rev = \"[0-9a-f]*\"" Cargo.toml | cut -d\" -f2) && curl -fsSL "https://raw.githubusercontent.com/anomalyco/rune/$rev/Cargo.toml" -o "$OUT/rune-Cargo.toml" && python3 scripts/check_rune_pins.py --rune-manifest "$OUT/rune-Cargo.toml"'
run_step contrast 'python3 scripts/check_contrast.py'
run_step fmt 'cargo fmt --all --check'
# Unset build-time release env vars for debug clippy/test so release bumps and local Google
# credentials do not invalidate the debug cache (and tests exercise the no-Google-client build).
run_step clippy 'env -u PENMAIL_VERSION -u PENMAIL_GOOGLE_CLIENT_ID -u PENMAIL_GOOGLE_CLIENT_SECRET cargo clippy --workspace --all-targets --locked -- -D warnings'
run_step test 'env -u PENMAIL_VERSION -u PENMAIL_GOOGLE_CLIENT_ID -u PENMAIL_GOOGLE_CLIENT_SECRET cargo test --workspace --locked'
if [[ $RELEASE == 1 ]]; then
  run_step bundle "scripts/bundle.sh ${BUNDLE_ARGS[*]}"
fi

TOTAL=$(( EPOCHSECONDS - START_ALL ))
python3 - "$OUT" "$SHA" "$BRANCH" "$DIRTY" "$STAMP" "$RELEASE" "$FAILED" "$TOTAL" \
  "$(sw_vers -productName) $(sw_vers -productVersion) $(uname -m)" "$(rustc --version)" <<'PY'
import json, sys
out, sha, branch, dirty, stamp, release, failed, total, host, rustc = sys.argv[1:11]
steps = []
for line in open(f"{out}/steps.tsv"):
    name, cmd, ok, secs, log = line.rstrip("\n").split("\t")
    steps.append({"name": name, "command": cmd, "passed": ok == "true", "seconds": float(secs), "log": log})
summary = {
    "sha": sha, "branch": branch, "dirty": dirty == "true", "started_utc": stamp, "host": host, "rustc": rustc,
    "release": release == "1", "passed": failed == "0", "seconds": int(total), "steps": steps,
}
json.dump(summary, open(f"{out}/summary.json", "w"), indent=2)
PY

echo "summary: $OUT/summary.json ($([[ $FAILED == 0 ]] && echo passed || echo FAILED) in ${TOTAL}s)"
exit $FAILED
