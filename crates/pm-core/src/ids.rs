use serde::{Deserialize, Serialize};

macro_rules! string_id {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(s: impl Into<String>) -> Self {
                Self(s.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                Self(s.to_owned())
            }
        }
    };
}

string_id!(
    /// A local account id (random, never sent anywhere).
    AccountId
);
string_id!(
    /// `<account>/<remote mailbox name>`, stable while the folder keeps its name.
    MailboxId
);
string_id!(
    /// `<mailbox id>/<uidvalidity>/<uid>` for IMAP, or the provider's own id.
    MessageId
);
string_id!(
    /// The root Message-ID of a conversation (or the message's own id when it has no thread).
    ThreadId
);

impl MailboxId {
    pub fn for_remote(account: &AccountId, remote: &str) -> Self {
        Self(format!("{}/{}", account.as_str(), remote))
    }
}

impl MessageId {
    pub fn imap(mailbox: &MailboxId, uid_validity: u32, uid: u32) -> Self {
        Self(format!("{}/{uid_validity}/{uid}", mailbox.as_str()))
    }
}
