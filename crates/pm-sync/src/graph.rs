//! Microsoft 365 and Outlook.com through Microsoft Graph. Milestone M2: delta queries for
//! sync, change-notification subscriptions renewed on the device, `sendMail`, and
//! `messageRules` for provider rules. OAuth (public client, PKCE) runs on the device.

use async_trait::async_trait;
use pm_core::{Mailbox, MessageMeta};

use crate::{Error, FetchBatch, Outgoing, Provider, Result};

/// Placeholder until M2: every call fails with [`Error::Unsupported`].
#[derive(Debug, Default)]
pub struct GraphProvider;

const NAME: &str = "Microsoft 365";

#[async_trait]
impl Provider for GraphProvider {
    async fn verify(&self) -> Result<()> {
        Err(Error::Unsupported(NAME))
    }
    async fn list_mailboxes(&self) -> Result<Vec<Mailbox>> {
        Err(Error::Unsupported(NAME))
    }
    async fn fetch_recent(&self, _: &Mailbox, _: u32) -> Result<FetchBatch> {
        Err(Error::Unsupported(NAME))
    }
    async fn fetch_raw(&self, _: &MessageMeta) -> Result<Vec<u8>> {
        Err(Error::Unsupported(NAME))
    }
    async fn send(&self, _: &Outgoing) -> Result<String> {
        Err(Error::Unsupported(NAME))
    }
    async fn apply(&self, ops: &[pm_store::Op]) -> Vec<Result<crate::Applied>> {
        ops.iter().map(|_| Err(Error::Unsupported(NAME))).collect()
    }
}
