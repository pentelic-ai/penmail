//! Product-name lookup per account ("Google Workspace", "Fastmail · IMAP", "iCloud Mail",
//! "Microsoft 365", "Microsoft Outlook", "Resend Inboxes", "Proton (Bridge)", "Yahoo", "Zoho",
//! or "IMAP").
//!
//! Uses the [`ProviderChoice`] recorded at setup whenever it names a concrete provider.
//! For generic IMAP accounts (or accounts without a recorded choice), infers the product from
//! the IMAP server host and falls back to `"IMAP"`.

use pm_core::{Account, ProviderKind};

use crate::state::ProviderChoice;

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain || (host.len() > domain.len() && host.ends_with(domain) && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

fn email_domain(email: &str) -> String {
    email.rsplit_once('@').map(|(_, d)| d.trim().to_ascii_lowercase()).unwrap_or_default()
}

fn google_name(email: &str) -> &'static str {
    let domain = email_domain(email);
    if matches!(domain.as_str(), "gmail.com" | "googlemail.com" | "gmail.example") { "Gmail" } else { "Google Workspace" }
}

fn microsoft_name(email: &str) -> &'static str {
    let domain = email_domain(email);
    if matches!(
        domain.as_str(),
        "outlook.com" | "outlook.example" | "hotmail.com" | "hotmail.example" | "live.com" | "live.example" | "msn.com" | "msn.example"
    ) || domain.starts_with("outlook.")
    {
        "Microsoft Outlook"
    } else {
        "Microsoft 365"
    }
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
    } else if host_matches(&h, "mail.yahoo.com") || host_matches(&h, "yahoo.com") {
        ProviderChoice::Yahoo
    } else if host_matches(&h, "zoho.com") || host_matches(&h, "zoho.eu") || host_matches(&h, "zohomail.com") {
        ProviderChoice::Zoho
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
        ProviderKind::Imap => account
            .imap
            .as_ref()
            .map(|s| {
                let h = s.imap.host.trim().to_ascii_lowercase();
                if matches!(h.as_str(), "127.0.0.1" | "localhost") && s.imap.port == 1143 {
                    ProviderChoice::Proton
                } else {
                    infer_imap_choice(&s.imap.host)
                }
            })
            .unwrap_or(ProviderChoice::OtherImap),
    }
}

/// Product name shown everywhere a provider label appears (identities, accounts settings,
/// account HUD, sidebar tooltips, route bars).
pub fn product_name(account: &Account, chosen: Option<ProviderChoice>) -> &'static str {
    match choice_for(account, chosen) {
        ProviderChoice::Microsoft => microsoft_name(&account.email),
        ProviderChoice::Resend => "Resend Inboxes",
        ProviderChoice::ICloud => "iCloud Mail",
        ProviderChoice::Fastmail => "Fastmail · IMAP",
        ProviderChoice::Proton => "Proton (Bridge)",
        ProviderChoice::Yahoo => "Yahoo",
        ProviderChoice::Zoho => "Zoho",
        ProviderChoice::Gmail => google_name(&account.email),
        ProviderChoice::OtherImap => "IMAP",
    }
}

/// Product name plus transport/protocol subtitle for Settings > Accounts rows.
pub fn protocol_label(account: &Account, chosen: Option<ProviderChoice>, shared: bool) -> String {
    let choice = choice_for(account, chosen);
    let name = match choice {
        ProviderChoice::Fastmail => "Fastmail",
        _ => product_name(account, chosen),
    };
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
            parent: None,
            send_mode: pm_core::SendMode::Unknown,
        }
    }

    #[test]
    fn infers_imap_hosts_to_product_names() {
        assert_eq!(product_name(&acct(ProviderKind::Imap, "me@alexrivera.example", Some("imap.fastmail.com")), None), "Fastmail · IMAP");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@icloud.example", Some("imap.mail.me.com")), None), "iCloud Mail");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@northwind.example", Some("imap.gmail.com")), None), "Google Workspace");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@gmail.example", Some("imap.gmail.com")), None), "Gmail");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@gmail.com", Some("imap.gmail.com")), None), "Gmail");
        assert_eq!(
            product_name(&acct(ProviderKind::Imap, "support@fernhill.example", Some("outlook.office365.com")), None),
            "Microsoft 365"
        );
        assert_eq!(
            product_name(&acct(ProviderKind::Imap, "alex.rivera@outlook.example", Some("outlook.office365.com")), None),
            "Microsoft Outlook"
        );
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@yahoo.example", Some("imap.mail.yahoo.com")), None), "Yahoo");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@zoho.example", Some("imap.zoho.com")), None), "Zoho");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", Some("mail.harbor.example")), None), "IMAP");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", None), None), "IMAP");

        // Proton Bridge loopback port 1143 maps to Proton (Bridge).
        let mut proton = acct(ProviderKind::Imap, "alex@proton.example", Some("127.0.0.1"));
        if let Some(im) = proton.imap.as_mut() {
            im.imap.port = 1143;
            im.imap.security = Security::StartTls;
            im.smtp = Endpoint::new("127.0.0.1", 1025, Security::StartTls);
        }
        assert_eq!(choice_for(&proton, None), ProviderChoice::Proton);
        assert_eq!(product_name(&proton, None), "Proton (Bridge)");
    }

    #[test]
    fn normalizes_case_trailing_dot_and_rejects_suffix_spoofs() {
        assert_eq!(product_name(&acct(ProviderKind::Imap, "me@alexrivera.example", Some("IMAP.FASTMAIL.COM.")), None), "Fastmail · IMAP");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "alex@icloud.example", Some("IMAP.MAIL.ME.COM")), None), "iCloud Mail");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", Some("notfastmail.com")), None), "IMAP");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", Some("evilgmail.com")), None), "IMAP");
        assert_eq!(product_name(&acct(ProviderKind::Imap, "ops@harbor.example", Some("notzoho.com")), None), "IMAP");
    }

    #[test]
    fn prefers_setup_provider_choice_when_known() {
        // Custom host chosen via Fastmail tile still reports Fastmail.
        let custom_fastmail = acct(ProviderKind::Imap, "me@alexrivera.example", Some("mail.proxy.example"));
        assert_eq!(product_name(&custom_fastmail, Some(ProviderChoice::Fastmail)), "Fastmail · IMAP");
        assert_eq!(choice_for(&custom_fastmail, Some(ProviderChoice::Fastmail)), ProviderChoice::Fastmail);

        // Custom host chosen via iCloud tile still reports iCloud Mail.
        let custom_icloud = acct(ProviderKind::Imap, "alex@icloud.example", Some("mail.proxy.example"));
        assert_eq!(product_name(&custom_icloud, Some(ProviderChoice::ICloud)), "iCloud Mail");

        // Generic OtherImap setup still infers well-known hosts (and leaves unknown hosts as IMAP).
        let fastmail_via_other = acct(ProviderKind::Imap, "me@alexrivera.example", Some("imap.fastmail.com"));
        assert_eq!(product_name(&fastmail_via_other, Some(ProviderChoice::OtherImap)), "Fastmail · IMAP");
        let unknown_via_other = acct(ProviderKind::Imap, "ops@harbor.example", Some("mail.harbor.example"));
        assert_eq!(product_name(&unknown_via_other, Some(ProviderChoice::OtherImap)), "IMAP");
    }

    #[test]
    fn maps_native_providers_and_protocol_labels() {
        let graph_work = acct(ProviderKind::Graph, "support@fernhill.example", None);
        let graph_consumer = acct(ProviderKind::Graph, "alex.rivera@outlook.example", None);
        let resend = acct(ProviderKind::Resend, "hello@harbor.example", None);
        let fastmail = acct(ProviderKind::Imap, "me@alexrivera.example", Some("imap.fastmail.com"));
        let icloud = acct(ProviderKind::Imap, "alex@icloud.example", Some("imap.mail.me.com"));
        let gw = acct(ProviderKind::Imap, "billing@northwind.example", Some("imap.gmail.com"));
        let generic = acct(ProviderKind::Imap, "ops@harbor.example", Some("mail.harbor.example"));

        assert_eq!(product_name(&graph_work, None), "Microsoft 365");
        assert_eq!(product_name(&graph_consumer, None), "Microsoft Outlook");
        assert_eq!(product_name(&resend, None), "Resend Inboxes");
        assert_eq!(protocol_label(&graph_work, None, false), "Microsoft 365 · OAuth 2.0");
        assert_eq!(protocol_label(&graph_consumer, None, false), "Microsoft Outlook · OAuth 2.0");
        assert_eq!(protocol_label(&resend, None, false), "Resend Inboxes · API");
        assert_eq!(protocol_label(&fastmail, None, false), "Fastmail · IMAP / SMTP");
        assert_eq!(protocol_label(&icloud, None, false), "iCloud Mail · IMAP / SMTP");
        assert_eq!(protocol_label(&gw, None, true), "Google Workspace · Shared · IMAP / SMTP");
        assert_eq!(protocol_label(&generic, None, false), "IMAP / SMTP");
        assert_eq!(protocol_label(&generic, None, true), "Shared · IMAP / SMTP");
    }
}
