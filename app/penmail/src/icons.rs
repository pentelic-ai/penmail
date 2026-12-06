//! Lucide icons (ISC licence) as Rune icons: 24-unit viewBox, 1.5 stroke, drawn in the
//! element's colour. And the Penmail mark from the brand kit.

use rune::Icon;

macro_rules! lucide {
    ($name:ident, $id:literal, $body:literal) => {
        pub static $name: Icon = Icon {
            name: $id,
            view: 24.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };
    };
}

lucide!(
    INBOX,
    "pm-inbox",
    r#"<polyline points="22 12 16 12 14 15 10 15 8 12 2 12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/>"#
);
lucide!(SEND, "pm-send", r#"<path d="m22 2-7 20-4-9-9-4Z"/><path d="M22 2 11 13"/>"#);
lucide!(FILE, "pm-file", r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v4a2 2 0 0 0 2 2h4"/>"#);
lucide!(
    ARCHIVE,
    "pm-archive",
    r#"<rect width="20" height="5" x="2" y="3" rx="1"/><path d="M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8"/><path d="M10 12h4"/>"#
);
lucide!(
    STAR,
    "pm-star",
    r#"<polygon points="12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2"/>"#
);
lucide!(
    TRASH,
    "pm-trash",
    r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/>"#
);
lucide!(CLOCK, "pm-clock", r#"<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>"#);
lucide!(PLUS, "pm-plus", r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#);
lucide!(SEARCH, "pm-search", r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#);
lucide!(
    LOG_OUT,
    "pm-log-out",
    r#"<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" x2="9" y1="12" y2="12"/>"#
);
lucide!(
    REFRESH,
    "pm-refresh",
    r#"<path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"/><path d="M16 16h5v5"/>"#
);
lucide!(SHIELD, "pm-shield", r#"<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10"/>"#);
lucide!(MAIL, "pm-mail", r#"<rect width="20" height="16" x="2" y="4"/><path d="m22 7-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7"/>"#);
lucide!(
    EXTERNAL,
    "pm-external",
    r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
);
lucide!(LOCK, "pm-lock", r#"<rect width="18" height="11" x="3" y="11"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>"#);
lucide!(ENTER, "pm-enter", r#"<polyline points="9 10 4 15 9 20"/><path d="M20 4v7a4 4 0 0 1-4 4H4"/>"#);
lucide!(
    SERVER,
    "pm-server",
    r#"<rect width="20" height="8" x="2" y="2"/><rect width="20" height="8" x="2" y="14"/><line x1="6" x2="6.01" y1="6" y2="6"/><line x1="6" x2="6.01" y1="18" y2="18"/>"#
);
lucide!(CLOSE, "pm-close", r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#);
lucide!(REPLY, "pm-reply", r#"<polyline points="9 17 4 12 9 7"/><path d="M20 18v-2a4 4 0 0 0-4-4H4"/>"#);
lucide!(
    REPLY_ALL,
    "pm-reply-all",
    r#"<polyline points="7 17 2 12 7 7"/><polyline points="12 17 7 12 12 7"/><path d="M22 18v-2a4 4 0 0 0-4-4H7"/>"#
);
lucide!(FORWARD, "pm-forward", r#"<polyline points="15 17 20 12 15 7"/><path d="M4 18v-2a4 4 0 0 1 4-4h12"/>"#);
lucide!(
    FOLDER,
    "pm-folder",
    r#"<path d="M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"/>"#
);
lucide!(
    KEYBOARD,
    "pm-keyboard",
    r#"<path d="M10 8h.01"/><path d="M12 12h.01"/><path d="M14 8h.01"/><path d="M16 12h.01"/><path d="M18 8h.01"/><path d="M6 8h.01"/><path d="M7 16h10"/><path d="M8 12h.01"/><rect width="20" height="16" x="2" y="4"/>"#
);
lucide!(
    WIFI_OFF,
    "pm-wifi-off",
    r#"<path d="M12 20h.01"/><path d="M8.5 16.43a5 5 0 0 1 7 0"/><path d="M2 8.82a15 15 0 0 1 4.17-2.65"/><path d="M10.66 5c4.01-.36 8.14.9 11.34 3.76"/><path d="M16.85 11.25a10 10 0 0 1 2.22 1.68"/><path d="M5 13a10 10 0 0 1 5.24-2.76"/><path d="m2 2 20 20"/>"#
);
lucide!(
    LAPTOP,
    "pm-laptop",
    r#"<path d="M20 16V7a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v9m16 0H4m16 0 1.28 2.55a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45L4 16"/>"#
);
lucide!(
    KEY,
    "pm-key",
    r#"<path d="M2.586 17.414A2 2 0 0 0 2 18.828V21a1 1 0 0 0 1 1h3a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h1a1 1 0 0 0 1-1v-1a1 1 0 0 1 1-1h.172a2 2 0 0 0 1.414-.586l.814-.814a6.5 6.5 0 1 0-4-4z"/><circle cx="16.5" cy="7.5" r=".5"/>"#
);
lucide!(FILTER, "pm-filter", r#"<path d="M3 6h18"/><path d="M7 12h10"/><path d="M10 18h4"/>"#);
lucide!(USER, "pm-user", r#"<path d="M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2"/><circle cx="12" cy="7" r="4"/>"#);
lucide!(CARD, "pm-card", r#"<rect width="20" height="14" x="2" y="5"/><path d="M2 10h20"/>"#);
lucide!(ARROW_LEFT, "pm-arrow-left", r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#);
lucide!(
    GEAR,
    "pm-gear",
    r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#
);
lucide!(CHECK, "pm-check", r#"<path d="M20 6 9 17l-5-5"/>"#);
lucide!(CHEVRON_RIGHT, "pm-chevron-right", r#"<path d="m9 18 6-6-6-6"/>"#);
lucide!(CHEVRON_DOWN, "pm-chevron-down", r#"<path d="m6 9 6 6 6-6"/>"#);
lucide!(
    PAPERCLIP,
    "pm-paperclip",
    r#"<path d="m21.44 11.05-9.19 9.19a6 6 0 0 1-8.49-8.49l8.57-8.57A4 4 0 1 1 18 8.84l-8.59 8.57a2 2 0 0 1-2.83-2.83l8.49-8.48"/>"#
);
lucide!(SIDEBAR, "pm-sidebar", r#"<rect width="18" height="18" x="3" y="3"/><path d="M9 3v18"/>"#);
lucide!(PEN, "pm-pen", r#"<path d="M12 20h9"/><path d="M16.5 3.5a2.12 2.12 0 0 1 3 3L7 19l-4 1 1-4Z"/>"#);
lucide!(
    ALERT,
    "pm-alert",
    r#"<circle cx="12" cy="12" r="10"/><line x1="12" x2="12" y1="8" y2="12"/><line x1="12" x2="12.01" y1="16" y2="16"/>"#
);

/// The Penmail mark (brand kit `mark.svg`): pocket at full ink, flap at 70%, lip at 20%.
pub static MARK: Icon = Icon {
    name: "pm-mark",
    view: 9.0,
    body: r#"<path fill="currentColor" d="M0 3h1v1h1v1h1v1h3V5h1V4h1V3h1v5H0Z"/><path fill="currentColor" opacity=".7" d="M0 1h9v1H7v1H6v1H5v1H4V4H3V3H2V2H0Z"/><path fill="currentColor" opacity=".2" d="M1 2h1v1H1z M2 3h1v1H2z M3 4h1v1H3z M7 2h1v1H7z M6 3h1v1H6z M5 4h1v1H5z"/>"#,
};

/// Gmail's mark, for the "coming soon" tile (brand colours, so drawn as-is).
pub static GMAIL: Icon = Icon {
    name: "pm-gmail",
    view: 0.0,
    body: r##"<svg viewBox="0 0 256 193"><path fill="#4285F4" d="M58.18 192.05V93.14L27.51 65.08L0 49.5v125.09c0 9.66 7.83 17.46 17.46 17.46z"/><path fill="#34A853" d="M197.82 192.05h40.73c9.66 0 17.46-7.83 17.46-17.46V49.5l-31.16 17.84l-27.03 25.8z"/><path fill="#EA4335" d="m58.18 93.14l-4.17-38.65l4.17-36.99L128 69.87l69.82-52.37l4.67 34.99l-4.67 40.65L128 145.51z"/><path fill="#FBBC04" d="M197.82 17.5v75.64L256 49.5V26.23c0-21.59-24.64-33.89-41.89-20.94z"/><path fill="#C5221F" d="M0 49.5l26.76 20.07l31.42 23.57V17.5L41.89 5.29C24.61-7.66 0 4.64 0 26.23z"/></svg>"##,
};

/// Microsoft's four squares.
pub static MICROSOFT: Icon = Icon {
    name: "pm-microsoft",
    view: 0.0,
    body: r##"<svg viewBox="0 0 256 256"><path fill="#F1511B" d="M121.67 121.67H0V0h121.67z"/><path fill="#80CC28" d="M256 121.67H134.33V0H256z"/><path fill="#00ADEF" d="M121.66 256H0V134.33h121.66z"/><path fill="#FBBC09" d="M256 256H134.33V134.33H256z"/></svg>"##,
};

/// Resend's mark (monochrome).
pub static RESEND: Icon = Icon {
    name: "pm-resend",
    view: 24.0,
    body: r#"<path fill="currentColor" d="M14.679 0c4.648 0 7.413 2.765 7.413 6.434s-2.765 6.434-7.413 6.434H12.33L24 24h-8.245l-8.88-8.44c-.636-.588-.93-1.273-.93-1.86c0-.831.587-1.565 1.713-1.883l4.574-1.224c1.737-.465 2.936-1.81 2.936-3.572c0-2.153-1.761-3.4-3.939-3.4H0V0z"/>"#,
};

/// Apple's iCloud mark (monochrome).
pub static ICLOUD: Icon = Icon {
    name: "pm-icloud",
    view: 24.0,
    body: r#"<path fill="currentColor" d="M13.762 4.29a6.5 6.5 0 0 0-5.669 3.332a3.6 3.6 0 0 0-1.523-.336a3.62 3.62 0 0 0-3.564 3.05A4.47 4.47 0 0 0 0 14.598a4.48 4.48 0 0 0 4.465 4.48h15.383A4.16 4.16 0 0 0 24 14.93a4.15 4.15 0 0 0-3.775-4.13a6.51 6.51 0 0 0-6.463-6.51"/>"#,
};
