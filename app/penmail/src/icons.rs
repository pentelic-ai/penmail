//! Lucide icons (ISC licence) as Rune icons: 24-unit viewBox, 1.5 stroke, drawn in the
//! element's colour. And the Penmail mark from the brand kit.

// All 40 canonical Lucide glyphs from brand-07 live here, whether or not every screen uses them yet.
#![allow(dead_code)]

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
lucide!(ARROW_RIGHT, "pm-arrow-right", r#"<path d="M5 12h14"/><path d="m12 5 7 7-7 7"/>"#);
lucide!(ARROW_UP, "pm-arrow-up", r#"<path d="m5 12 7-7 7 7"/><path d="M12 19V5"/>"#);
lucide!(ARROW_DOWN, "pm-arrow-down", r#"<path d="M12 5v14"/><path d="m19 12-7 7-7-7"/>"#);
lucide!(
    GEAR,
    "pm-gear",
    r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#
);
lucide!(CHECK, "pm-check", r#"<path d="M20 6 9 17l-5-5"/>"#);
lucide!(
    COPY,
    "pm-copy",
    r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
);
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

// Additional canonical brand-07 Lucide glyphs (13 missing + 5 canonical swaps).
lucide!(
    IMAGE,
    "pm-image",
    r#"<rect width="18" height="18" x="3" y="3" rx="2" ry="2"/><circle cx="9" cy="9" r="2"/><path d="m21 15l-3.086-3.086a2 2 0 0 0-2.828 0L6 21"/>"#
);
lucide!(LINK_2, "pm-link-2", r#"<path d="M9 17H7A5 5 0 0 1 7 7h2m6 0h2a5 5 0 1 1 0 10h-2m-7-5h8"/>"#);
lucide!(BOLD, "pm-bold", r#"<path d="M6 12h9a4 4 0 0 1 0 8H7a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h7a4 4 0 0 1 0 8"/>"#);
lucide!(ITALIC, "pm-italic", r#"<path d="M19 4h-9m4 16H5M15 4L9 20"/>"#);
lucide!(CODE, "pm-code", r#"<path d="m16 18l6-6l-6-6M8 6l-6 6l6 6"/>"#);
lucide!(
    QUOTE,
    "pm-quote",
    r#"<path d="M16 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2a1 1 0 0 1 1 1v1a2 2 0 0 1-2 2a1 1 0 0 0-1 1v2a1 1 0 0 0 1 1a6 6 0 0 0 6-6V5a2 2 0 0 0-2-2zM5 3a2 2 0 0 0-2 2v6a2 2 0 0 0 2 2a1 1 0 0 1 1 1v1a2 2 0 0 1-2 2a1 1 0 0 0-1 1v2a1 1 0 0 0 1 1a6 6 0 0 0 6-6V5a2 2 0 0 0-2-2z"/>"#
);
lucide!(
    SPARKLES,
    "pm-sparkles",
    r#"<path d="M11.017 2.814a1 1 0 0 1 1.966 0l1.051 5.558a2 2 0 0 0 1.594 1.594l5.558 1.051a1 1 0 0 1 0 1.966l-5.558 1.051a2 2 0 0 0-1.594 1.594l-1.051 5.558a1 1 0 0 1-1.966 0l-1.051-5.558a2 2 0 0 0-1.594-1.594l-5.558-1.051a1 1 0 0 1 0-1.966l5.558-1.051a2 2 0 0 0 1.594-1.594zM20 2v4m2-2h-4"/><circle cx="4" cy="20" r="2"/>"#
);
lucide!(COMMAND, "pm-command", r#"<path d="M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3"/>"#);
lucide!(
    TAG,
    "pm-tag",
    r#"<path d="M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z"/><circle cx="7.5" cy="7.5" r=".5"/>"#
);
lucide!(
    USERS,
    "pm-users",
    r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2M16 3.128a4 4 0 0 1 0 7.744M22 21v-2a4 4 0 0 0-3-3.87"/><circle cx="9" cy="7" r="4"/>"#
);
lucide!(
    BELL,
    "pm-bell",
    r#"<path d="M10.268 21a2 2 0 0 0 3.464 0m-10.47-5.674A1 1 0 0 0 4 17h16a1 1 0 0 0 .74-1.673C19.41 13.956 18 12.499 18 8A6 6 0 0 0 6 8c0 4.499-1.411 5.956-2.738 7.326"/>"#
);
lucide!(GLOBE, "pm-globe", r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20a14.5 14.5 0 0 0 0-20M2 12h20"/>"#);
lucide!(ELLIPSIS, "pm-ellipsis", r#"<circle cx="12" cy="12" r="1"/><circle cx="19" cy="12" r="1"/><circle cx="5" cy="12" r="1"/>"#);
lucide!(
    SHIELD_CHECK,
    "pm-shield-check",
    r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12l2 2l4-4"/>"#
);
lucide!(
    FILE_TEXT,
    "pm-file-text",
    r#"<path d="M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z"/><path d="M14 2v5a1 1 0 0 0 1 1h5M10 9H8m8 4H8m8 4H8"/>"#
);
lucide!(
    SQUARE_PEN,
    "pm-square-pen",
    r#"<path d="M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z"/>"#
);
lucide!(
    ALERT_TRIANGLE,
    "pm-alert-triangle",
    r#"<path d="m21.73 18l-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3M12 9v4m0 4h.01"/>"#
);
lucide!(
    TRASH_2,
    "pm-trash-2",
    r#"<path d="M10 11v6m4-6v6m5-11v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6M3 6h18M8 6V4a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v2"/>"#
);
lucide!(
    BOOK_OPEN,
    "pm-book-open",
    r#"<path d="M2 3h6a4 4 0 0 1 4 4v14a3 3 0 0 0-3-3H2z"/><path d="M22 3h-6a4 4 0 0 0-4 4v14a3 3 0 0 1 3-3h7z"/>"#
);
lucide!(
    IMAGE_OFF,
    "pm-image-off",
    r#"<line x1="2" y1="2" x2="22" y2="22"/><path d="M10.41 10.41a2 2 0 1 1-2.83-2.83"/><line x1="13.5" y1="13.5" x2="6" y2="21"/><line x1="18" y1="12" x2="21" y2="15"/><path d="M3.59 3.59A1.99 1.99 0 0 0 3 5v14a2 2 0 0 0 2 2h14c.55 0 1.052-.22 1.41-.59"/><path d="M21 15V5a2 2 0 0 0-2-2H9"/>"#
);
lucide!(
    DOWNLOAD,
    "pm-download",
    r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>"#
);
lucide!(
    SHARE,
    "pm-share",
    r#"<path d="M4 12v8a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-8"/><polyline points="16 6 12 2 8 6"/><line x1="12" y1="2" x2="12" y2="15"/>"#
);
lucide!(ARCHIVE_ZIP, "pm-archive-zip", r#"<path d="M21 8v13H3V8"/><path d="M1 3h22v5H1z"/><path d="M10 12h4"/>"#);
lucide!(BOOK, "pm-book", r#"<path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/>"#);
lucide!(ARROW_UP_RIGHT, "pm-arrow-up-right", r#"<path d="M7 7h10v10"/><path d="M7 17 17 7"/>"#);
lucide!(
    UPLOAD,
    "pm-upload",
    r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>"#
);

// Package A inbox glyphs from inbox-02..09 HTML designs.
lucide!(
    LIST_DENSE,
    "pm-list-dense",
    r#"<line x1="3" y1="6" x2="21" y2="6"/><line x1="3" y1="10" x2="21" y2="10"/><line x1="3" y1="14" x2="21" y2="14"/><line x1="3" y1="18" x2="21" y2="18"/>"#
);
lucide!(
    CHECK_SQUARE,
    "pm-check-square",
    r#"<polyline points="9 11 12 14 22 4"/><path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11"/>"#
);
lucide!(GIT_MERGE, "pm-git-merge", r#"<circle cx="18" cy="18" r="3"/><circle cx="6" cy="6" r="3"/><path d="M6 21V9a9 9 0 0 0 9 9"/>"#);
lucide!(SIDEBAR_OPEN, "pm-sidebar-open", r#"<rect width="18" height="18" x="3" y="3"/><path d="M9 3v18"/><path d="m14 9 3 3-3 3"/>"#);
lucide!(
    SUNRISE,
    "pm-sunrise",
    r#"<path d="M12 2v8"/><path d="m4.93 10.93 1.41 1.41"/><path d="M2 18h2"/><path d="M20 18h2"/><path d="m19.07 10.93-1.41 1.41"/><path d="M22 22H2"/><path d="m8 6 4-4 4 4"/><path d="M16 18a4 4 0 0 0-8 0"/>"#
);
lucide!(
    SUN,
    "pm-sun",
    r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2"/><path d="M12 20v2"/><path d="m4.93 4.93 1.41 1.41"/><path d="m17.66 17.66 1.41 1.41"/><path d="M2 12h2"/><path d="M20 12h2"/>"#
);
lucide!(
    CALENDAR,
    "pm-calendar",
    r#"<rect x="3" y="4" width="18" height="18" rx="2"/><line x1="16" y1="2" x2="16" y2="6"/><line x1="8" y1="2" x2="8" y2="6"/><line x1="3" y1="10" x2="21" y2="10"/>"#
);
lucide!(
    CALENDAR_CLOCK,
    "pm-calendar-clock",
    r#"<path d="M21 7.5V6a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h3.5"/><path d="M16 2v4"/><path d="M8 2v4"/><path d="M3 10h5"/><circle cx="16" cy="16" r="6"/><path d="M16 14v2.2l1.6 1"/>"#
);
lucide!(
    RECEIPT,
    "pm-receipt",
    r#"<path d="M4 2v20l2-1 2 1 2-1 2 1 2-1 2 1 2-1 2 1V2l-2 1-2-1-2 1-2-1-2 1-2-1-2 1Z"/><path d="M16 8h-6a2 2 0 1 0 0 4h4a2 2 0 1 1 0 4H8"/><path d="M12 17.5v-11"/>"#
);
lucide!(
    GRIP_VERTICAL,
    "pm-grip-vertical",
    r#"<circle cx="9" cy="5" r="1"/><circle cx="9" cy="12" r="1"/><circle cx="9" cy="19" r="1"/><circle cx="15" cy="5" r="1"/><circle cx="15" cy="12" r="1"/><circle cx="15" cy="19" r="1"/>"#
);
lucide!(
    MAIL_CHECK,
    "pm-mail-check",
    r#"<path d="M22 13V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v12c0 1.1.9 2 2 2h8"/><path d="m22 7-8.97 5.7a1.94 1.94 0 0 1-2.06 0L2 7"/><path d="m16 19 2 2 4-4"/>"#
);
lucide!(MINUS, "pm-minus", r#"<line x1="5" y1="12" x2="19" y2="12"/>"#);
lucide!(AT_SIGN, "pm-at-sign", r#"<circle cx="12" cy="12" r="4"/><path d="M16 8v5a3 3 0 0 0 6 0v-1a10 10 0 1 0-4 8"/>"#);
lucide!(
    GIT_BRANCH,
    "pm-git-branch",
    r#"<line x1="6" x2="6" y1="3" y2="15"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"#
);
lucide!(
    MONITOR,
    "pm-monitor",
    r#"<rect width="20" height="14" x="2" y="3"/><line x1="8" x2="16" y1="21" y2="21"/><line x1="12" x2="12" y1="17" y2="21"/>"#
);
lucide!(CHEVRON_LEFT, "pm-chevron-left", r#"<path d="m15 18-6-6 6-6"/>"#);
lucide!(MAC_MINI, "pm-mac-mini", r#"<rect width="20" height="8" x="2" y="8"/><path d="M6 12h.01"/>"#);
lucide!(
    ALIGN_LEFT,
    "pm-align-left",
    r#"<line x1="21" y1="6" x2="3" y2="6"/><line x1="15" y1="12" x2="3" y2="12"/><line x1="17" y1="18" x2="3" y2="18"/>"#
);
lucide!(
    CPU,
    "pm-cpu",
    r#"<rect x="4" y="4" width="16" height="16" rx="2"/><rect x="9" y="9" width="6" height="6"/><path d="M9 2v2M15 2v2M9 20v2M15 20v2M2 9h2M2 15h2M20 9h2M20 15h2"/>"#
);
lucide!(
    SHIELD_ALERT,
    "pm-shield-alert",
    r#"<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10"/><path d="M12 8v4"/><path d="M12 16h.01"/>"#
);
lucide!(
    HARD_DRIVE,
    "pm-hard-drive",
    r#"<line x1="22" y1="12" x2="2" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" y1="16" x2="6.01" y2="16"/><line x1="10" y1="16" x2="10.01" y2="16"/>"#
);
lucide!(CORNER_UP_LEFT, "pm-corner-up-left", r#"<polyline points="9 14 4 9 9 4"/><path d="M20 20v-7a4 4 0 0 0-4-4H4"/>"#);

/// Pointer cursor arrow for hover state specs (`compose-06` #02).
pub static POINTER: Icon = Icon {
    name: "pm-pointer",
    view: 24.0,
    body: r#"<path fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round" d="m4 4 7 17 2.5-6.5L20 12 4 4z"/>"#,
};
lucide!(EYE, "pm-eye", r#"<path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/>"#);
lucide!(
    EYE_OFF,
    "pm-eye-off",
    r#"<path d="M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49"/><path d="M14.084 14.158a3 3 0 0 1-4.242-4.242"/><path d="M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143"/><path d="m2 2 20 20"/>"#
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

/// Fastmail's circular navy, blue and gold emblem.
pub static FASTMAIL: Icon = Icon {
    name: "pm-fastmail",
    view: 0.0,
    body: r##"<svg viewBox="0 0 64 64"><circle cx="32" cy="32" r="30" fill="#173963"/><path fill="#4578E6" d="M32 2a30 30 0 0 1 29.8 26.8C54 22.5 43.8 19 32 19c-9.8 0-18.3 4.2-23.4 11A30 30 0 0 1 32 2z"/><path fill="#F5B731" d="M57.6 47.6A30 30 0 0 1 12.6 54.8c8.8-3.8 16.5-10 22.8-18.2 7.5 1.8 15.2 5.4 22.2 11z"/><circle cx="29" cy="31" r="11" fill="#FFFFFF"/><circle cx="31.5" cy="31" r="5.5" fill="#173963"/></svg>"##,
};

/// Google's multicolor G mark (for the "Gmail coming soon" info banner on account-11).
pub static GOOGLE: Icon = Icon {
    name: "pm-google",
    view: 0.0,
    body: r##"<svg viewBox="0 0 256 262"><path fill="#4285F4" d="M255.878 133.451c0-10.734-.871-18.567-2.756-26.69H130.55v48.448h71.947c-1.45 12.04-9.283 30.172-26.69 42.356l-.244 1.622 38.755 30.023 2.685.268c24.659-22.774 38.875-56.282 38.875-96.027"/><path fill="#34A853" d="M130.55 261.1c35.248 0 64.839-11.605 86.453-31.622l-41.196-31.913c-11.024 7.688-25.82 13.055-45.257 13.055-34.523 0-63.824-22.773-74.269-54.25l-1.531.13-40.298 31.187-.527 1.465C35.393 231.798 79.49 261.1 130.55 261.1"/><path fill="#FBBC05" d="M56.281 156.37c-2.756-8.123-4.351-16.827-4.351-25.82 0-8.994 1.595-17.697 4.206-25.82l-.073-1.73L15.26 71.312l-1.335.635C5.077 89.644 0 109.517 0 130.55s5.077 40.905 13.925 58.602l42.356-32.782"/><path fill="#EB4335" d="M130.55 50.479c24.514 0 41.05 10.589 50.479 19.438l36.844-35.974C195.245 12.91 165.798 0 130.55 0 79.49 0 35.393 29.301 13.925 71.947l42.211 32.783c10.59-31.477 39.891-54.251 74.414-54.251"/></svg>"##,
};

/// Proton Mail's folded-envelope mark (monochrome).
pub static PROTON: Icon = Icon {
    name: "pm-proton",
    view: 24.0,
    body: r#"<path fill="currentColor" d="m15.24 8.998l3.656-3.073v15.81H2.482C1.11 21.735 0 20.609 0 19.223V6.944l7.58 6.38a2.186 2.186 0 0 0 2.871-.042l4.792-4.284zm-5.456 3.538l1.809-1.616a2.44 2.44 0 0 1-1.178-.533L.905 2.395A.552.552 0 0 0 0 2.826v2.811l8.226 6.923a1.186 1.186 0 0 0 1.558-.024M23.871 2.463a.55.55 0 0 0-.776-.068l-3.199 2.688v16.653h1.623c1.371 0 2.481-1.127 2.481-2.513V2.824a.55.55 0 0 0-.129-.36z"/>"#,
};

/// Yahoo's wordmark (monochrome, tinted per theme).
pub static YAHOO: Icon = Icon::svg(
    "pm-yahoo",
    r#"<svg viewBox="0 0 512 143"><path fill="currentColor" d="M0 34.607h30.475l17.69 45.324l17.95-45.324h29.7l-44.68 107.436H21.306l12.268-28.409zm126.676-1.808c-22.856 0-37.318 20.532-37.318 40.934c0 22.985 15.883 41.193 36.931 41.193c15.754 0 21.694-9.556 21.694-9.556v7.49h26.6V34.607h-26.6v7.102c-.13 0-6.715-8.91-21.307-8.91m5.682 25.18c10.589 0 16.012 8.394 16.012 15.883c0 8.135-5.81 16.142-16.012 16.142c-8.393 0-16.012-6.844-16.012-15.754c0-9.04 6.07-16.27 16.012-16.27m51.265 54.88V0h27.763v41.967s6.585-9.168 20.402-9.168c16.916 0 26.86 12.655 26.86 30.604v49.457h-27.635V70.118c0-6.07-2.84-12.01-9.426-12.01c-6.715 0-10.201 5.94-10.201 12.01v42.742zM306.038 32.8c-26.214 0-41.838 19.886-41.838 41.322c0 24.276 18.853 40.934 41.967 40.934c22.34 0 41.838-15.883 41.838-40.547c0-26.988-20.532-41.709-41.967-41.709m.258 25.31c9.297 0 15.625 7.747 15.625 15.882c0 6.973-5.94 15.625-15.625 15.625c-8.91 0-15.495-7.102-15.495-15.754c0-8.135 5.423-15.754 15.495-15.754m87.938-25.31c-26.214 0-41.839 19.886-41.839 41.322c0 24.276 18.853 40.934 41.968 40.934c22.34 0 41.838-15.883 41.838-40.547c0-26.988-20.403-41.709-41.967-41.709m.258 25.31c9.297 0 15.625 7.747 15.625 15.882c0 6.973-5.94 15.625-15.625 15.625c-8.91 0-15.496-7.102-15.496-15.754c0-8.135 5.553-15.754 15.496-15.754m63.66 19.498c10.202 0 18.466 8.264 18.466 18.466c0 10.2-8.264 18.465-18.465 18.465s-18.466-8.264-18.466-18.465s8.265-18.466 18.466-18.466m24.536-6.715H449.5L478.943 0H512z"/></svg>"#,
);

/// Zoho's four interlocking brand squares (clear on dark and light surfaces).
pub static ZOHO: Icon = Icon::svg(
    "pm-zoho",
    r##"<svg viewBox="0 0 512 176"><path fill="#089949" d="M228.648 174.915c-3.905 0-7.861-.812-11.665-2.485l-81.146-36.161c-14.505-6.441-21.047-23.532-14.606-38.037l36.16-81.146C163.832 2.58 180.924-3.962 195.43 2.479l81.146 36.161c14.505 6.441 21.047 23.532 14.606 38.037l-36.16 81.146c-4.819 10.752-15.368 17.092-26.373 17.092m-4.92-17.7c6.137 2.738 13.339-.05 16.077-6.137l36.161-81.146c2.739-6.137-.05-13.338-6.137-16.077l-81.196-36.16c-6.137-2.74-13.339.05-16.077 6.136l-36.161 81.146c-2.739 6.137.05 13.338 6.136 16.077z"/><path fill="#F9B21D" d="M483.193 174.966h-88.855c-15.874 0-28.807-12.933-28.807-28.807V57.304c0-15.875 12.933-28.807 28.807-28.807h88.855c15.874 0 28.807 12.932 28.807 28.807v88.855c0 15.874-12.933 28.807-28.807 28.807M394.338 45.132c-6.694 0-12.172 5.477-12.172 12.172v88.855c0 6.694 5.478 12.172 12.172 12.172h88.855c6.695 0 12.172-5.478 12.172-12.172V57.304c0-6.695-5.477-12.172-12.172-12.172z"/><path fill="#E42527" d="m150.443 73.584l-11.969 26.778c-.152.304-.304.558-.456.811l4.666 28.807c1.065 6.644-3.45 12.882-10.042 13.947l-87.74 14.2a12.3 12.3 0 0 1-9.078-2.13c-2.637-1.876-4.361-4.716-4.869-7.911l-14.2-87.74a12.3 12.3 0 0 1 2.13-9.078c1.876-2.637 4.717-4.361 7.912-4.868l87.739-14.201c.66-.101 1.319-.152 1.927-.152c5.833 0 11.056 4.26 12.02 10.245l4.717 29.01l12.374-27.743l-.659-3.905C142.38 23.983 127.57 13.282 111.9 15.818l-87.74 14.2A28.2 28.2 0 0 0 5.445 41.531C.931 47.769-.844 55.376.374 62.984l14.2 87.74c1.217 7.607 5.325 14.25 11.563 18.764c4.92 3.601 10.752 5.427 16.788 5.427c1.521 0 3.093-.102 4.665-.355l87.74-14.2c15.671-2.537 26.372-17.346 23.836-33.017z"/><path fill="#2D82D2" d="m255.68 115.475l12.881-28.857l-3.651-26.83c-.457-3.194.406-6.39 2.384-8.976s4.818-4.26 8.063-4.666l88.044-11.97c.558-.05 1.116-.1 1.674-.1c2.637 0 5.173.862 7.354 2.485c.405.304.76.659 1.115.963a29 29 0 0 1 14.759-8.317a28.1 28.1 0 0 0-5.833-5.934c-6.136-4.666-13.693-6.644-21.3-5.63l-88.145 11.97c-7.608 1.014-14.404 4.97-19.02 11.106c-4.665 6.137-6.643 13.694-5.629 21.301zm149.816 14.86l-11.564-85.203c-6.491.203-11.715 5.578-11.715 12.12v25.004l6.847 50.31c.456 3.196-.406 6.39-2.384 8.977s-4.818 4.26-8.064 4.666l-88.044 11.97c-3.195.456-6.39-.406-8.976-2.384s-4.26-4.818-4.666-8.064l-4.058-29.872l-12.882 28.857l.457 3.246c1.014 7.608 4.97 14.404 11.107 19.019c5.071 3.854 11.107 5.883 17.395 5.883c1.32 0 2.638-.101 3.956-.254l87.942-11.867c7.608-1.014 14.404-4.97 19.02-11.107c4.665-6.137 6.643-13.693 5.629-21.3"/></svg>"##,
);

/// Penmail app icon variant 1/2: bold geometric 'P' pen-nib mark (settings-05).
pub static APP_ICON_NIB: Icon = Icon {
    name: "pm-app-nib",
    view: 24.0,
    body: r##"<path fill-rule="evenodd" clip-rule="evenodd" fill="currentColor" d="M5.5 3H13.6C17.2 3 19.5 5.1 19.5 8.4C19.5 11.7 17.2 13.8 13.6 13.8H9V17.4L7.25 21.4L5.5 17.4V3ZM9 6V10.8H13.1C15 10.8 16.1 9.9 16.1 8.4C16.1 6.9 15 6 13.1 6H9Z"/><circle cx="7.25" cy="15.3" r="1.25" fill="#6B8FFF"/>"##,
};

/// Penmail app icon variant 3: crisp 14x14 pixel bitmap 'P.' mark (settings-05).
pub static APP_ICON_PIXEL: Icon = Icon {
    name: "pm-app-pixel",
    view: 14.0,
    body: r##"<rect x="3" y="2" width="2" height="10" fill="currentColor"/><rect x="5" y="2" width="4" height="2" fill="currentColor"/><rect x="9" y="3" width="2" height="4" fill="currentColor"/><rect x="5" y="6" width="4" height="2" fill="currentColor"/><rect x="7" y="4" width="1" height="1" fill="#6B8FFF"/><rect x="10" y="10" width="2" height="2" fill="#6B8FFF"/>"##,
};

#[cfg(test)]
pub(crate) const BRAND_07_ADDED: &[&Icon] = &[
    &IMAGE,
    &LINK_2,
    &BOLD,
    &ITALIC,
    &CODE,
    &QUOTE,
    &SPARKLES,
    &COMMAND,
    &TAG,
    &USERS,
    &BELL,
    &GLOBE,
    &ELLIPSIS,
    &SHIELD_CHECK,
    &FILE_TEXT,
    &SQUARE_PEN,
    &ALERT_TRIANGLE,
    &TRASH_2,
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn added_brand_07_icons_are_unique_lucide_glyphs() {
        let mut names = HashSet::new();
        assert_eq!(BRAND_07_ADDED.len(), 18);
        for ic in BRAND_07_ADDED {
            assert_eq!(ic.view, 24.0, "{}", ic.name);
            assert!(ic.name.starts_with("pm-"), "{}", ic.name);
            assert!(names.insert(ic.name), "duplicate icon name {}", ic.name);
            assert!(ic.body.contains(r#"stroke-width="1.5""#), "{}", ic.name);
        }
    }

    #[test]
    fn eye_icons_are_valid_lucide_glyphs() {
        for ic in [&EYE, &EYE_OFF] {
            assert_eq!(ic.view, 24.0);
            assert!(ic.name.starts_with("pm-eye"));
            assert!(ic.body.contains(r#"stroke-width="1.5""#));
        }
        assert_ne!(EYE.name, EYE_OFF.name);
    }
}
