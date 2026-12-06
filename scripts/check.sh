#!/bin/zsh
# Penmail's CI gate. It runs on this Mac only: Penmail uses no hosted CI.
#
#   scripts/check.sh             # Rune pins, fmt, clippy -D warnings, tests
#   scripts/check.sh --release   # … then scripts/bundle.sh (pass more bundle flags after it,
#                                #     e.g. --release --dev --notarize)
#
# Writes .local-ci/<UTC timestamp>-<short sha>/summary.json (sha, branch, dirty flag, each
# command with pass/fail and seconds) plus a log per step, and prints the summary path.
# Exits non-zero when any step fails. scripts/install-hooks.sh runs it before every push.
set -uo pipefail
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

STEPS_JSON=()
FAILED=0
START_ALL=$EPOCHSECONDS

json_escape() { python3 -c 'import json,sys; print(json.dumps(sys.argv[1]))' "$1"; }

run_step() {
  local name=$1; shift
  local cmd="$*"
  local log="$OUT/$name.log"
  local t0=$EPOCHREALTIME
  printf '%-10s %s ... ' "$name" "$cmd"
  if eval "$cmd" >"$log" 2>&1; then
    local ok=true; echo "ok"
  else
    local ok=false; FAILED=1; echo "FAILED (see $log)"
  fi
  local secs=$(printf '%.1f' $(( EPOCHREALTIME - t0 )))
  STEPS_JSON+=("{\"name\":$(json_escape $name),\"command\":$(json_escape $cmd),\"passed\":$ok,\"seconds\":$secs,\"log\":$(json_escape $log)}")
}

run_step rune-pins 'git show HEAD:Cargo.toml >/dev/null && rev=$(grep -m1 -o "rev = \"[0-9a-f]*\"" Cargo.toml | cut -d\" -f2) && curl -fsSL "https://raw.githubusercontent.com/anomalyco/rune/$rev/Cargo.toml" -o "$OUT/rune-Cargo.toml" && python3 scripts/check_rune_pins.py --rune-manifest "$OUT/rune-Cargo.toml"'
run_step fmt 'cargo fmt --all --check'
run_step clippy 'cargo clippy --workspace --all-targets --locked -- -D warnings'
run_step test 'cargo test --workspace --locked'
if [[ $RELEASE == 1 ]]; then
  run_step bundle "scripts/bundle.sh ${BUNDLE_ARGS[*]}"
fi

TOTAL=$(( EPOCHSECONDS - START_ALL ))
PASSED=$([[ $FAILED == 0 ]] && echo true || echo false)
{
  echo "{"
  echo "  \"sha\": \"$SHA\","
  echo "  \"branch\": $(json_escape $BRANCH),"
  echo "  \"dirty\": $DIRTY,"
  echo "  \"started_utc\": \"$STAMP\","
  echo "  \"host\": $(json_escape "$(sw_vers -productName) $(sw_vers -productVersion) $(uname -m)"),"
  echo "  \"rustc\": $(json_escape "$(rustc --version)"),"
  echo "  \"release\": $([[ $RELEASE == 1 ]] && echo true || echo false),"
  echo "  \"passed\": $PASSED,"
  echo "  \"seconds\": $TOTAL,"
  echo "  \"steps\": ["
  local_i=0
  for s in "${STEPS_JSON[@]}"; do
    local_i=$((local_i + 1))
    if [[ $local_i -lt ${#STEPS_JSON[@]} ]]; then echo "    $s,"; else echo "    $s"; fi
  done
  echo "  ]"
  echo "}"
} > "$OUT/summary.json"
python3 -m json.tool "$OUT/summary.json" >/dev/null || { echo "summary.json is not valid JSON" >&2; exit 1; }

echo "summary: $OUT/summary.json ($([[ $FAILED == 0 ]] && echo passed || echo FAILED) in ${TOTAL}s)"
exit $FAILED
