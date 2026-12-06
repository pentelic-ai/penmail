#!/bin/zsh
# Installs a git pre-push hook that runs scripts/check.sh before anything is pushed (main and
# every PR branch). Penmail has no hosted CI: this hook and scripts/check.sh are the gate.
#
#   scripts/install-hooks.sh
#
# Skip once, knowingly, with `git push --no-verify`.
set -euo pipefail
cd "${0:A:h}/.."

HOOK="$(git rev-parse --git-path hooks)/pre-push"
mkdir -p "${HOOK:h}"
cat > "$HOOK" <<'EOF'
#!/bin/zsh
# Installed by scripts/install-hooks.sh: the local CI gate runs before every push.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
# Deleting a remote branch pushes nothing to check.
while read -r local_ref local_sha remote_ref remote_sha; do
  if [[ "$local_sha" != 0000000000000000000000000000000000000000 ]]; then
    exec scripts/check.sh
  fi
done
EOF
chmod +x "$HOOK"
echo "installed $HOOK"
