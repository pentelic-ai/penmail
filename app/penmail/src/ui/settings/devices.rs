//! Settings > Devices (`Account · 06 Settings · Devices`).

use rune::{El, col, el, icon, row, text};

use crate::icons;
use crate::settings::{Section, SignedOutDevice};
use crate::state::AppState;
use crate::theme::{Ink, mono, sans, size};
use crate::ui::limit_sheet::{meter, plan_badge};
use crate::ui::parts::{Size, Tone, button, toggle};

use super::{open, page_header, sec_head, set_row_dense};

fn ago(ts: Option<&str>, now: i64) -> String {
    let Some(t) = ts.and_then(|t| time::OffsetDateTime::parse(t, &time::format_description::well_known::Rfc3339).ok()) else {
        return String::new();
    };
    let d = now - t.unix_timestamp();
    match d {
        ..120 => "Active now".into(),
        120..3600 => format!("Last active {} min ago", d / 60),
        3600..86_400 => format!("Last active {} h ago", d / 3600),
        _ => format!("Last active {} days ago", d / 86_400),
    }
}

fn device_icon(model: Option<&str>) -> &'static rune::Icon {
    let m = model.unwrap_or("").to_ascii_lowercase();
    if m.contains("mini") {
        &icons::MAC_MINI
    } else if m.contains("imac") || m.contains("studio") || m.contains("display") {
        &icons::MONITOR
    } else {
        &icons::LAPTOP
    }
}

pub(super) fn devices(s: &AppState, i: &Ink) -> El {
    let st = s.settings.as_ref();
    let list = st.and_then(|st| st.loaded.devices.clone()).unwrap_or_default();
    let signed_out = st.map(|st| st.loaded.signed_out_devices.clone()).unwrap_or_default();
    let limit = s.me.as_ref().and_then(|m| m.plan_limits.devices);
    let plan = s.me.as_ref().map(|m| m.plan_name()).unwrap_or("Free");
    let used = list.len() as u32;
    let now = s.now_secs();
    let mut body = col().w_full();
    if let Some(l) = limit {
        body = body.child(
            row()
                .mt(20.0)
                .w_full()
                .px(20.0)
                .py(16.0)
                .gaps(14.0, 28.0)
                .center_y()
                .flex_wrap()
                .fill(i.bg)
                .border(1.0, i.border)
                .child(
                    meter(i, "Devices", &format!("{used} of {l} devices on {plan}"), if l == 0 { 1.0 } else { used as f32 / l as f32 })
                        .grow(1.0)
                        .min_w(220.0),
                )
                .child(
                    row()
                        .grow(1.0)
                        .min_w(220.0)
                        .gap(12.0)
                        .center_y()
                        .child(
                            text(if used >= l {
                                "To add another, sign one out or move to Plus."
                            } else {
                                "Each device keeps its own mailbox passwords in its Keychain."
                            })
                            .font(sans(size::SM, 400.0))
                            .color(i.muted)
                            .grow(1.0)
                            .min_w(0.0)
                            .wrap(),
                        )
                        .child(
                            button(i, "see-plus", "See Plus", None, Tone::Ghost, Size::Sm)
                                .shrink_by(0.0)
                                .on_press(|s: &mut AppState| open(s, Section::Plan)),
                        ),
                ),
        );
    }
    body = body.child(sec_head(i, "Signed in", &format!("{used} device{}", if used == 1 { "" } else { "s" })));
    if let Some(e) = st.and_then(|st| st.loaded.devices_error.clone()) {
        body = body.child(text(e).font(sans(size::SM, 400.0)).color(i.warning).mt(12.0));
    }
    for d in list {
        let model_text = [d.model.clone(), d.os.clone(), d.app_version.clone().map(|v| format!("Penmail {v}"))]
            .into_iter()
            .flatten()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let id = d.id.clone();
        let dev_for_remove = d.clone();
        let confirm = st.and_then(|st| st.confirm_remove.clone()).as_deref() == Some(d.id.as_str());
        let control = if d.current {
            button(i, "this-mac-sign-out", "Sign out", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| s.confirm_sign_out = true)
        } else if confirm {
            row()
                .gap(6.0)
                .child(button(i, &format!("keep-{id}"), "Keep", None, Tone::Quiet, Size::Sm).on_press(|s: &mut AppState| {
                    if let Some(st) = &mut s.settings {
                        st.confirm_remove = None;
                    }
                }))
                .child(button(i, &format!("remove-yes-{id}"), "Sign it out", None, Tone::Ink, Size::Sm).on_press(
                    move |s: &mut AppState| {
                        if let Some(st) = &mut s.settings {
                            st.confirm_remove = None;
                        }
                        if s.sample {
                            let now_s = s.now_secs();
                            if let Some(st) = &mut s.settings {
                                if let Some(list) = &mut st.loaded.devices {
                                    list.retain(|x| x.id != dev_for_remove.id);
                                }
                                st.loaded.signed_out_devices.insert(
                                    0,
                                    SignedOutDevice {
                                        id: dev_for_remove.id.clone(),
                                        name: dev_for_remove.name.clone(),
                                        model: dev_for_remove.model.clone(),
                                        os: dev_for_remove.os.clone(),
                                        app_version: dev_for_remove.app_version.clone(),
                                        signed_out_at: "Signed out just now".into(),
                                        revoked_unix: now_s,
                                    },
                                );
                            }
                            return;
                        }
                        crate::worker::remove_device(dev_for_remove.clone());
                    },
                ))
        } else {
            button(i, &format!("remove-{}", d.id), "Sign out device", None, Tone::Ghost, Size::Sm).on_press(move |s: &mut AppState| {
                if let Some(st) = &mut s.settings {
                    st.confirm_remove = Some(id.clone());
                }
            })
        };
        body = body.child(
            row()
                .key(format!("device-{}", d.id))
                .w_full()
                .py(14.0)
                .gap(14.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                .child(
                    row()
                        .size(32.0, 32.0)
                        .center()
                        .fill(i.bg)
                        .border(1.0, i.border_strong)
                        .child(icon(device_icon(d.model.as_deref()), 16.0).color(i.emphasis)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(4.0)
                        .child(
                            row()
                                .w_full()
                                .min_w(0.0)
                                .gap(8.0)
                                .center_y()
                                .child(text(d.name.clone()).font(sans(size::BASE, 400.0)).color(i.ink).truncate())
                                .child(if d.current {
                                    row()
                                        .h(18.0)
                                        .px(6.0)
                                        .shrink_by(0.0)
                                        .center()
                                        .fill(i.accent_soft)
                                        .border(1.0, i.accent)
                                        .child(text("This Mac").font(mono(size::XS)).color(i.accent))
                                } else {
                                    el()
                                }),
                        )
                        .child(text(model_text).font(mono(size::XS)).color(i.muted).truncate()),
                )
                .child(
                    text(if d.current { "Active now".to_owned() } else { ago(d.last_seen_at.as_deref(), now) })
                        .font(mono(size::XS))
                        .color(if d.current { i.success } else { i.muted })
                        .w(180.0)
                        .truncate(),
                )
                .child(row().w(180.0).justify_end().child(control)),
        );
    }

    if !signed_out.is_empty() {
        body = body.child(sec_head(i, "Signed out", "Last 30 days"));
        for d in signed_out {
            let model_text = [d.model.clone(), d.os.clone(), d.app_version.clone().map(|v| format!("Penmail {v}"))]
                .into_iter()
                .flatten()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            body = body.child(
                row()
                    .key(format!("device-signed-out-{}", d.id))
                    .w_full()
                    .py(14.0)
                    .gap(14.0)
                    .center_y()
                    .opacity(0.6)
                    .border_sides([0.0, 0.0, 1.0, 0.0], i.border)
                    .child(
                        row()
                            .size(32.0, 32.0)
                            .center()
                            .fill(i.bg)
                            .border(1.0, i.border_strong)
                            .child(icon(device_icon(d.model.as_deref()), 16.0).color(i.emphasis)),
                    )
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(4.0)
                            .child(text(d.name).font(sans(size::BASE, 400.0)).color(i.ink).truncate())
                            .child(text(model_text).font(mono(size::XS)).color(i.muted).truncate()),
                    )
                    .child(text(d.signed_out_at).font(mono(size::XS)).color(i.muted).w(180.0).truncate())
                    .child(row().w(180.0).justify_end().child(text("Removed").font(mono(size::XS)).color(i.muted))),
            );
        }
    }

    let approve_on = s.approve_devices;
    body = body
        .child(sec_head(i, "New devices", "End-to-end encrypted"))
        .child(set_row_dense(
            i,
            "Approve new devices from this Mac",
            "A new device shows a 6-digit code. Approve it here when both codes match.",
            toggle(i, "approve-toggle", "Approve new devices from this Mac", approve_on).on_press(|s: &mut AppState| {
                s.approve_devices = !s.approve_devices;
                if !s.sample {
                    crate::worker::set_pref(crate::account::keys::APPROVE_DEVICES, if s.approve_devices { "true" } else { "false" });
                }
            }),
        ))
        .child(set_row_dense(
            i,
            "Signing out a device",
            "Its slot frees up right away. It stops syncing next time it goes online; mail already on it stays there.",
            text("Frees a slot now").font(mono(size::XS)).color(i.muted),
        ));
    col()
        .w_full()
        .child(page_header(
            i,
            "Pentelic account",
            "Devices",
            "Devices signed in to your account. Each device keeps its own mailbox passwords in its Keychain.",
            plan_badge(i, plan),
        ))
        .child(body)
}
