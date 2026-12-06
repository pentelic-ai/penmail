//! Incoming email attachment metadata and formatting helpers.

use serde::{Deserialize, Serialize};

use crate::MessageId;

/// One attachment or inline media part belonging to a message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// Stable id within the message (IMAP MIME part section like "2" or "1.2", Graph attachment
    /// id, Resend attachment id, or "mime-<n>").
    pub id: String,
    /// The message this attachment belongs to.
    pub message: MessageId,
    /// Display filename, e.g. `Brightwater-MSA-2027-v3.pdf`.
    pub filename: String,
    /// Lowercased MIME content type, e.g. `application/pdf`, `image/png`, `text/calendar`.
    pub content_type: String,
    /// Size in bytes (exact once fetched, or estimated from IMAP BODYSTRUCTURE octets).
    pub size: u64,
    /// Content-ID header without angle brackets, when present (for `cid:` inline images).
    pub content_id: Option<String>,
    /// True when marked `Content-Disposition: inline` or embedded via `cid:`.
    pub inline: bool,
    /// Provider locator for on-demand downloads (IMAP section, Graph attachment id, Resend id).
    pub part_id: Option<String>,
}

impl Attachment {
    /// Lowercase file extension without leading dot, if any.
    pub fn extension(&self) -> Option<String> {
        let (_, ext) = self.filename.rsplit_once('.')?;
        let ext = ext.trim();
        if ext.is_empty() || ext.len() > 10 {
            return None;
        }
        Some(ext.to_ascii_lowercase())
    }

    pub fn is_image(&self) -> bool {
        self.content_type.starts_with("image/")
            || matches!(self.extension().as_deref(), Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "bmp" | "tif" | "tiff"))
    }

    pub fn is_pdf(&self) -> bool {
        self.content_type == "application/pdf" || matches!(self.extension().as_deref(), Some("pdf"))
    }

    pub fn is_calendar(&self) -> bool {
        self.content_type.starts_with("text/calendar")
            || self.content_type == "application/ics"
            || matches!(self.extension().as_deref(), Some("ics"))
    }

    pub fn is_archive(&self) -> bool {
        matches!(
            self.content_type.as_str(),
            "application/zip" | "application/x-zip-compressed" | "application/gzip" | "application/x-tar" | "application/x-7z-compressed"
        ) || matches!(self.extension().as_deref(), Some("zip" | "tar" | "gz" | "tgz" | "7z" | "rar"))
    }

    /// Short uppercase type label ("PDF", "PNG", "ZIP", "ICS", ...).
    pub fn ext_label(&self) -> String {
        if let Some(ext) = self.extension() {
            return ext.to_ascii_uppercase();
        }
        if self.is_pdf() {
            return "PDF".into();
        }
        if self.is_calendar() {
            return "ICS".into();
        }
        if let Some((_, sub)) = self.content_type.split_once('/') {
            let short = sub.split(['+', ';']).next().unwrap_or(sub).trim();
            if !short.is_empty() && short.len() <= 6 {
                return short.to_ascii_uppercase();
            }
        }
        "FILE".into()
    }

    /// Filename sanitized for writing to a local temp directory or Save panel.
    pub fn safe_filename(&self) -> String {
        let base = self.filename.rsplit(['/', '\\']).next().unwrap_or(&self.filename).trim();
        let cleaned: String = base.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':' | '\0')).collect();
        let cleaned = cleaned.trim_matches('.').trim();
        if cleaned.is_empty() {
            let ext = self.ext_label().to_ascii_lowercase();
            format!("attachment.{ext}")
        } else {
            cleaned.to_owned()
        }
    }

    /// Concise card metadata line, e.g. `"PDF · 1.4 MB"` or `"PNG · 412 KB"`.
    pub fn card_meta(&self) -> String {
        format!("{} · {}", self.ext_label(), format_size(self.size))
    }
}

/// Formats a byte count into Penmail's compact file-size strings ("1.4 MB", "412 KB", "840 B").
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", (b / KB).round())
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn att(name: &str, ct: &str, size: u64) -> Attachment {
        Attachment {
            id: "1".into(),
            message: MessageId::new("m1"),
            filename: name.into(),
            content_type: ct.into(),
            size,
            content_id: None,
            inline: false,
            part_id: Some("2".into()),
        }
    }

    #[test]
    fn classifies_types_and_formats_sizes() {
        let pdf = att("Brightwater-MSA-2027-v3.pdf", "application/pdf", 1_468_006);
        assert!(pdf.is_pdf());
        assert!(!pdf.is_image());
        assert_eq!(pdf.ext_label(), "PDF");
        assert_eq!(format_size(pdf.size), "1.4 MB");
        assert_eq!(pdf.card_meta(), "PDF · 1.4 MB");

        let png = att("redlines-p4.png", "image/png", 412 * 1024);
        assert!(png.is_image());
        assert_eq!(png.card_meta(), "PNG · 412 KB");

        let zip = att("exhibits-q1.zip", "application/zip", 19_084_083);
        assert!(zip.is_archive());
        assert_eq!(format_size(zip.size), "18.2 MB");

        let ics = att("invite.ics", "text/calendar; method=REQUEST", 1024);
        assert!(ics.is_calendar());
        assert_eq!(format_size(512), "512 B");
    }

    #[test]
    fn sanitizes_unsafe_filenames() {
        let bad = att("../../etc/passwd", "text/plain", 10);
        assert_eq!(bad.safe_filename(), "passwd");
        let empty = att("...", "application/pdf", 10);
        assert_eq!(empty.safe_filename(), "attachment.pdf");
    }
}
