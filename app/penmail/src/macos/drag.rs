//! Drag-and-drop state and hit-testing:
//! - Message rows dragged onto sidebar folders (same-account move, or cross-account copy-then-archive
//!   through the op log; hovering a collapsed account for 400 ms auto-expands its folder tree).
//!
//! Folder drag-to-reorder lives in A's sidebar tree (`ui/inbox/sidebar.rs::tree_item`).

use std::time::{Duration, Instant};

use pm_core::{AccountId, MailboxId, MailboxRole, MessageId};
use rune::{Drag, Phase, Tx, WakeKey};

use crate::motion;
use crate::state::AppState;

/// How long hovering a collapsed account during a message drag waits before expanding it (`states-09`).
pub const AUTO_EXPAND_DELAY: Duration = Duration::from_millis(400);
/// Minimum pointer travel (points) before a press promotes to a drag gesture.
pub const DRAG_START_SLOP: f32 = 5.0;

/// Sidebar destination under the pointer during a message-row drag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DropTarget {
    /// Top-level smart/role folder (e.g. Archive, Trash, Snoozed).
    Role { role: MailboxRole, label: String },
    /// An account's Inbox row (same or different account).
    AccountInbox { account_id: AccountId, account_label: String, account_color: u8 },
    /// A specific folder inside an expanded account tree.
    Mailbox {
        account_id: AccountId,
        account_label: String,
        account_color: u8,
        mailbox_id: MailboxId,
        mailbox_name: String,
        remote_name: String,
        role: MailboxRole,
    },
}

impl DropTarget {
    pub fn is_cross_account(&self, source_account: &AccountId) -> bool {
        match self {
            DropTarget::Role { .. } => false,
            DropTarget::AccountInbox { account_id, .. } | DropTarget::Mailbox { account_id, .. } => account_id != source_account,
        }
    }

    pub fn destination_label(&self) -> String {
        match self {
            DropTarget::Role { label, .. } => label.clone(),
            DropTarget::AccountInbox { account_label, .. } => format!("{account_label} / Inbox"),
            DropTarget::Mailbox { account_label, mailbox_name, .. } => format!("{account_label} / {mailbox_name}"),
        }
    }

    pub fn target_color(&self) -> Option<u8> {
        match self {
            DropTarget::Role { .. } => None,
            DropTarget::AccountInbox { account_color, .. } | DropTarget::Mailbox { account_color, .. } => Some(*account_color),
        }
    }

    pub fn matches_folder(&self, account_id: &AccountId, mailbox_id: &MailboxId) -> bool {
        matches!(self, DropTarget::Mailbox { account_id: a, mailbox_id: m, .. } if a == account_id && m == mailbox_id)
    }

    pub fn matches_account(&self, account_id: &AccountId) -> bool {
        matches!(self, DropTarget::AccountInbox { account_id: a, .. } if a == account_id)
    }
}

/// Stage of an in-flight cross-account copy reported by `pm-sync`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopyStage {
    #[default]
    Queued,
    Fetching,
    Appending {
        bytes: usize,
    },
    Archiving,
}

/// A cross-account copy in flight after a drop (`states-09`): shown until `pm-sync` reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyProgress {
    /// Op-log id when driven by the live `pm-sync` worker (`None` in sample shots).
    pub op_id: Option<i64>,
    pub source_email: String,
    pub source_color: u8,
    pub dest_label: String,
    pub dest_color: Option<u8>,
    /// Live copy stage reported by `pm_sync::cross_account_copy`.
    pub stage: CopyStage,
    /// What the toast says once the copy lands.
    pub done_text: String,
}

impl CopyProgress {
    pub fn status_label(&self) -> &'static str {
        match self.stage {
            CopyStage::Queued | CopyStage::Fetching | CopyStage::Appending { .. } => "Copying",
            CopyStage::Archiving => "Archiving",
        }
    }

    pub fn fraction(&self) -> Option<f32> {
        match self.stage {
            CopyStage::Queued => None,
            CopyStage::Fetching => Some(0.25),
            CopyStage::Appending { .. } => Some(0.65),
            CopyStage::Archiving => Some(0.90),
        }
    }
}

/// An active message-row drag session (`states-09` Panel 02).
#[derive(Clone, Debug)]
pub struct RowDrag {
    pub message_id: MessageId,
    pub source_email: String,
    pub source_color: u8,
    pub sender: String,
    pub subject: String,
    pub thread_count: u32,
    /// Current pointer coordinates in window points.
    pub pointer: [f32; 2],
    /// Resolved drop destination under the pointer, if any.
    pub target: Option<DropTarget>,
    /// Collapsed account currently hovered, with start timestamp for 400 ms auto-expand.
    pub hover_collapsed: Option<(AccountId, Instant)>,
}

/// Active drag state embedded in `MacosState`.
#[derive(Clone, Debug, Default)]
pub struct DragState {
    pub row: Option<RowDrag>,
}

impl DragState {
    pub fn is_dragging_message(&self, id: &MessageId) -> bool {
        self.row.as_ref().is_some_and(|r| &r.message_id == id)
    }
}

/// Resolves a sidebar key picked by `Tx::elements_at_in("sidebar", ...)` into a [`DropTarget`].
pub fn resolve_sidebar_target(s: &AppState, keys: &[String]) -> Option<DropTarget> {
    for k in keys {
        // A's sidebar tree rows (`tree-mb-<mailbox id>`).
        if let Some(mb_str) = k.strip_prefix("tree-mb-")
            && let Some(mb) = s.inbox.mailboxes.iter().find(|m| m.id.as_str() == mb_str)
            && let Some(acct) = s.account(&mb.account)
        {
            return Some(DropTarget::Mailbox {
                account_id: acct.id.clone(),
                account_label: acct.label().to_owned(),
                account_color: acct.color,
                mailbox_id: mb.id.clone(),
                mailbox_name: mb.name.clone(),
                remote_name: mb.remote_name.clone(),
                role: mb.role,
            });
        }
        if let Some(acct_str) = k.strip_prefix("f-acct-") {
            let acct_id = AccountId::new(acct_str);
            if let Some(acct) = s.account(&acct_id) {
                return Some(DropTarget::AccountInbox {
                    account_id: acct.id.clone(),
                    account_label: acct.label().to_owned(),
                    account_color: acct.color,
                });
            }
        }
        match k.as_str() {
            "f-archive" => return Some(DropTarget::Role { role: MailboxRole::Archive, label: "Archive".into() }),
            "f-trash" => return Some(DropTarget::Role { role: MailboxRole::Trash, label: "Trash".into() }),
            _ => {}
        }
    }
    None
}

/// Handles `El::on_drag` on a message row (`ui/inbox/row.rs`).
pub fn handle_row_drag(message_id: MessageId, s: &mut AppState, d: &mut Drag, tx: &mut Tx) {
    match d.phase {
        Phase::Down => {
            d.set_data_xy([d.x, d.y]);
        }
        Phase::Move => {
            let dist = d.dx.hypot(d.dy);
            if s.macos.drag.row.is_none() {
                if dist < DRAG_START_SLOP {
                    return;
                }
                let Some(it) = s.items.iter().find(|it| it.meta.id == message_id) else {
                    return;
                };
                let sender = it.meta.from.as_ref().map(|f| f.display().to_owned()).unwrap_or_else(|| "(no sender)".into());
                let subject = if it.meta.subject.is_empty() { "(no subject)".into() } else { it.meta.subject.clone() };
                let dragged_threads = if s.inbox.is_checked(&message_id) { s.inbox.bulk_selected.len().max(1) as u32 } else { 1 };
                s.macos.context_menu = None;
                s.macos.drag.row = Some(RowDrag {
                    message_id: message_id.clone(),
                    source_email: it.account_email.clone(),
                    source_color: it.account_color,
                    sender,
                    subject,
                    thread_count: dragged_threads,
                    pointer: d.window_point(),
                    target: None,
                    hover_collapsed: None,
                });
                s.fx.haptics.push(motion::haptic::DRAG_LIFT);
            }
            let [wx, wy] = d.window_point();
            if let Some(drag) = s.macos.drag.row.as_mut() {
                drag.pointer = [wx, wy];
            }
            tx.elements_at_in("sidebar", wx, wy, move |s: &mut AppState, stack, tx| {
                let keys: Vec<String> = stack.into_iter().filter_map(|p| p.key().map(str::to_owned)).collect();
                let next_target = resolve_sidebar_target(s, &keys);
                let hovered_acct = match &next_target {
                    Some(DropTarget::AccountInbox { account_id, .. }) if !s.inbox.expanded_accounts.contains(account_id) => {
                        Some(account_id.clone())
                    }
                    _ => None,
                };
                if let Some(drag) = s.macos.drag.row.as_mut() {
                    if drag.target != next_target {
                        if next_target.is_some() {
                            s.fx.haptics.push(motion::haptic::DROP_TARGET);
                        }
                        drag.target = next_target;
                    }
                    match (hovered_acct, &drag.hover_collapsed) {
                        (Some(acct), Some((prev, _))) if prev == &acct => {}
                        (Some(acct), _) => {
                            drag.hover_collapsed = Some((acct, Instant::now()));
                            tx.wake_after_key(WakeKey::new(7), AUTO_EXPAND_DELAY);
                        }
                        (None, _) => {
                            drag.hover_collapsed = None;
                        }
                    }
                }
            });
        }
        Phase::Up => {
            let finished = s.macos.drag.row.take();
            if d.cancelled() {
                return;
            }
            if let Some(drag) = finished
                && let Some(target) = drag.target
            {
                s.drop_message_on_target(&drag.message_id, target);
            }
        }
    }
}

/// Checks the 400 ms auto-expand timer when dragging a message over a collapsed account.
pub fn poll_auto_expand(s: &mut AppState, tx: &mut Tx) -> bool {
    let Some(drag) = s.macos.drag.row.as_mut() else {
        return false;
    };
    let Some((acct, since)) = drag.hover_collapsed.clone() else {
        return false;
    };
    if s.inbox.expanded_accounts.contains(&acct) {
        drag.hover_collapsed = None;
        return false;
    }
    let elapsed = since.elapsed();
    if elapsed >= AUTO_EXPAND_DELAY {
        drag.hover_collapsed = None;
        s.expand_account(&acct);
        return true;
    }
    tx.wake_after_key(WakeKey::new(7), AUTO_EXPAND_DELAY.saturating_sub(elapsed));
    false
}
