#!/bin/zsh
# Renders every screen headless with sample data into docs/shots/ (dark) and docs/shots/light/
# (light) at 1440×900 @2x, for comparing against the Doop canvas frames. No network, no Keychain.
set -euo pipefail
cd "${0:A:h}/.."
cargo build -p penmail
BIN="${CARGO_TARGET_DIR:-target}/debug/penmail"
mkdir -p docs/shots/light
SCENES=(
  welcome waiting inbox add add-imap add-microsoft add-microsoft-waiting add-microsoft-abandoned add-resend compose reply reply-from forward
  undo send-failed move archived backfill search palette palette-filtered snooze shortcuts
  limit-mailboxes limit-devices offline sign-out encryption-setup encryption-unlock approve-device
  settings-account settings-devices settings-plan settings-rules settings-privacy settings-notifications rules-new
  limit-rules send-later send-later-free first-sync syncing empty
  onboarding-welcome onboarding-providers onboarding-reconnect onboarding-microsoft onboarding-imap onboarding-imap-test onboarding-resend onboarding-resend-dns
  onboarding-accounts onboarding-personalize onboarding-shortcuts onboarding-first-sync onboarding-first-inbox inbox-zero
  reading-01 reading-02 reading-04 reading-05 reading-06 reading-09 reading-long-thread-real
  inbox-unified inbox-needs-reply inbox-account-filter inbox-bulk-select inbox-select-all inbox-snoozed inbox-merged
  inbox-sidebar-tree inbox-collapsed-rail inbox-morning-briefing inbox-starred inbox-follow-ups compose-follow-up
  search-suggest search-no-results go-to-account triage
  settings-accounts settings-account-detail settings-identities settings-signatures settings-appearance settings-keyboard
  reading-summary morning-briefing settings-privacy-ai
  compose-autocomplete compose-markdown compose-schedule compose-templates compose-send-states compose-focus compose-drafts reply-sending
  menubar context-menu drag-folder drag-copying
  states-03 states-04 states-05 states-06 outbox reauth-microsoft reauth-imap reauth-resend check-all reader-skeleton
  bounce rate-limited tls-warning disk-full compose-failed compose-offline account-unreachable
)
for scene in "${SCENES[@]}"; do
  "$BIN" --scene "$scene" --theme dark --snap "docs/shots/$scene.png" --size 1440x900 --settle >/dev/null
  echo "docs/shots/$scene.png"
  "$BIN" --scene "$scene" --theme light --snap "docs/shots/light/$scene.png" --size 1440x900 --settle >/dev/null
  echo "docs/shots/light/$scene.png"
done
