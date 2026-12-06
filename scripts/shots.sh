#!/bin/zsh
# Renders every screen headless with sample data into docs/shots/ (1440×900 @2x), for comparing
# against the Doop canvas frames. No network, no Keychain.
set -euo pipefail
cd "${0:A:h}/.."
cargo build -p penmail
for scene in welcome waiting inbox add add-imap add-microsoft add-resend compose reply reply-from forward undo send-failed move archived backfill search palette palette-filtered snooze shortcuts limit-mailboxes limit-devices offline sign-out encryption-setup encryption-unlock approve-device settings-account settings-devices settings-plan settings-rules settings-privacy rules-new limit-rules send-later send-later-free empty; do
  ./target/debug/penmail --scene "$scene" --snap "docs/shots/$scene.png" --size 1440x900 --settle >/dev/null
  echo "docs/shots/$scene.png"
done
