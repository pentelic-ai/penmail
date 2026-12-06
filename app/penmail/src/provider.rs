//! Product-name lookup per account ("Google Workspace", "Fastmail", "iCloud",
//! "Microsoft 365", "Resend", or "IMAP").
//!
//! Uses the [`ProviderChoice`] recorded at setup whenever it names a concrete provider.
//! For generic IMAP accounts (or accounts without a recorded choice), infers the product from
//! the IMAP server host and falls back to `"IMAP"`.

use pm_core::{Account, ProviderKind};

use crate::state::ProviderChoice;

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || (host.len() > domain.len() && host.ends_with(domain) && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn google_name(email: &str) -> &'static str {
    let domain = email.rsplit_once('@').map(|(_, d)| d.trim().to_ascii_lowercase()).unwrap_or_default();
    if matches!(domain.as_str(), "gmail.com" | "googlemail.com" | "gmail.example") { "Gmail" } else { "Google Workspace" }
}

/// Infers a known provider from an IMAP server host name.
pub fn infer_imap_choice(host: &str) -> ProviderChoice {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty() {
        return ProviderChoice::OtherImap;
    }
    if host_matches(&h, "fastmail.com") || host_matches(&h, "fastmail.example") || h == "mail.messagingengine.com" {
        ProviderChoice::Fastmail
    } else if host_matches(&h, "mail.me.com") || host_matches(&h, "icloud.com") {
        ProviderChoice::ICloud
    } else if host_matches(&h, "gmail.com") || host_matches(&h, "googlemail.com") {
        ProviderChoice::Gmail
    } else if host_matches(&h, "office365.com") || h == "imap-mail.outlook.com" {
        ProviderChoice::Microsoft
    } else {
        ProviderChoice::OtherImap
    }
}

/// Resolves the UI [`ProviderChoice`] for an account, preferring the choice picked at setup
/// when it names a concrete provider and otherwise inferring from [`Account::provider`] and
/// the IMAP host.
pub fn choice_for(account: &Account, chosen: Option<ProviderChoice>) -> ProviderChoice {
    if let Some(c) = chosen
        && c != ProviderChoice::OtherImap
    {
        return c;
    }
    match account.provider {
        ProviderKind::Graph => ProviderChoice::Microsoft,
        ProviderKind::Resend => ProviderChoice::Resend,
        ProviderKind::Gmail => ProviderChoice::Gmail,
        ProviderKind::Imap => account.imap.as_ref().map(|s| infer_imap_choice(&s.imap.host)).unwrap_or(ProviderChoice::OtherImap),
    }
}

/// Product name shown everywhere a provider label appears (identities, accounts settings,
/// account HUD, sidebar tooltips, route bars).
pub fn product_name(account: &Account, chosen: Option<ProviderChoice>) -> &'static str {
    match choice_for(account, chosen) {
        ProviderChoice::Microsoft => "Microsoft 365",
        ProviderChoice::Resend => "Resend",
        ProviderChoice::ICloud => "iCloud",
        ProviderChoice::Fastmail => "Fastmail",
        ProviderChoice::Gmail => google_name(&account.email),
        ProviderChoice::OtherImap => "IMAP",
    }
}

/// Product name plus transport/protocol subtitle for Settings > Accounts rows.
pub fn protocol_label(account: &Account, chosen: Option<ProviderChoice>, shared: bool) -> String {
    let name = product_name(account, chosen);
    let proto = match account.provider {
        ProviderKind::Graph | ProviderKind::Gmail => "OAuth 2.0",
        ProviderKind::Resend => "API",
        ProviderKind::Imap => "IMAP / SMTP",
    };
    if name == "IMAP" {
        if shared { format!("Shared · {proto}") } else { proto.to_owned() }
    } else if shared {
        format!("{name} · Shared · {proto}")
    } else {
        format!("{name} · {proto}")
    }
}

#[cfg(test)]
mod tests {
    use pm_core::{Account, AccountId, Endpoint, ImapSettings, ProviderKind, Security};

    use super::*;

    fn acct(provider: ProviderKind, email: &str, host: Option<&str>) -> Account {
        Account {
            id: AccountId::new("a1"),
            provider,
            email: email.into(),
            display_name: None,
            color: 0,
            imap: host.map(|h| ImapSettings {
                imap: Endpoint::new(h, 993, Security::Tls),
                smtp: Endpoint::new("smtp.example", 465, Security::Tls),
                username: email.into(),
            }),
            aliases: Vec::new(),
        }
    }

    #[test]
    fn infers_imap_hosts_to_product_names() {
        assert_eq!(product_name(&acct(ProviderKind::Imap, "me@alexrivera.example", Some("imap.fastmail.com")), None), "Fastmail");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@icloud.example", Some("imap.mail.me.com")), None), "iCloud");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@northwind.example", Some("imap.gmail.com")), None), "Google Workspace");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@gmail.example", Some("imap.gmail.com")), None), "Gmail");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@gmail.com", Some("imap.gmail.com")), None), "Gmail");
        assert_eq!(
            product_name(&acct(ProviderKind::Imap, "support@fernhill.example", Some("outlook.office365.com")), None),
            "Microsoft 365"
        );
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", Some("mail.harbor.example")), None), "IMAP");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", None), None), "IMAP");
    }

    #[test]
    fn normalizes_case_trailing_dot_and_rejects_suffix_spoofs() {
        assert_eq!(product_name(&acct(ProviderKind::Imap, "me@alexrivera.example", Some("IMAP.FASTMAIL.COM.")), None), "Fastmail");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@icloud.example", Some("IMAP.MAIL.ME.COM")), None), "iCloud");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", Some("notfastmail.com")), None), "IMAP");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", Some("evilgmail.com")), None), "IMAP");
    }

    #[test]
    fn prefers_setup_provider_choice_when_known() {
        // Custom host chosen via Fastmail tile still reports Fastmail.
        let custom_fastmail = acct(ProviderKind::Imap, "me@alexrivera.example", Some("mail.proxy.example"));
        assert_eq!(product_name(&custom_fastmail, Some(ProviderChoice::Fastmail)), "Fastmail");
        assert_eq!(choice_for(&custom_fastmail, Some(ProviderChoice::Fastmail)), ProviderChoice::Fastmail);

        // Custom host chosen via iCloud tile still reports iCloud.
        let custom_icloud = acct(ProviderKind::Imap, "alex@icloud.example", Some("mail.proxy.example"));
        assert_eq!(product_name(&custom_icloud, Some(ProviderChoice::ICloud)), "iCloud");

        // Generic OtherImap setup still infers well-known hosts (and leaves unknown hosts as IMAP).
        let fastmail_via_other = acct(ProviderKind::Imap, "me@alexrivera.example", Some("imap.fastmail.com"));
        assert_eq!(product_name(&fastmail_via_other, Some(ProviderChoice::OtherImap)), "Fastmail");
        let unknown_via_other = acct(ProviderKind::Imap, "ops@harbor.example", Some("mail.harbor.example"));
        assert_eq!(product_name(&unknown_via_other, Some(ProviderChoice::OtherImap)), "IMAP");
    }

    #[test]
    fn maps_native_providers_and_protocol_labels() {
        let graph = acct(ProviderKind::Graph, "support@fernhill.example", None);
        let resend = acct(ProviderKind::Resend, "hello@harbor.example", None);
        let gw = acct(ProviderKind::Imap, "billing@northwind.example", Some("imap.gmail.com"));
        let generic = acct(ProviderKind::Imap, "ops@harbor.example", Some("mail.harbor.example"));

        assert_eq!(product_name(&graph, None), "Microsoft 365");
        assert_eq!(product_name(&resend, None), "Resend");
        assert_eq!(protocol_label(&graph, None, false), "Microsoft 365 · OAuth 2.0");
        assert_eq!(protocol_label(&resend, None, false), "Resend · API");
        assert_eq!(protocol_label(&gw, None, true), "Google Workspace · Shared · IMAP / SMTP");
        assert_eq!(protocol_label(&generic, None, false), "IMAP / SMTP");
        assert_eq!(protocol_label(&generic, None, true), "Shared · IMAP / SMTP");
    }
}
