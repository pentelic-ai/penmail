#!/usr/bin/env python3
"""Writes docs/MOTION.md: every @keyframes in the Doop canvas mirror, with its frames, what it
animates, its timing, and how the app implements it (or why not).

    python3 scripts/motion-inventory.py [--designs ../designs]

The canvas side (names, frames, selectors, timing) is read from the HTML and component CSS each
run; the app side is the STATUS table below, kept by hand. A keyframe missing from STATUS is
listed as "todo", so nothing new on the canvas goes unnoticed.
"""
import argparse
import collections
import glob
import os
import re

# name -> (status, trigger, Rune implementation / reason)
# status: done | n/a (not an app surface: marketing, spec-board demo loops, brand boards)
#         | later (surface not built yet in the app)
STATUS = {}


def s(names, status, trigger, how):
    for n in names.split():
        STATUS[n] = (status, trigger, how)


# ── Loops and indicators ─────────────────────────────────────────────
s("st-spin-cell", "done", "busy states", "`parts::spinner`: four `Cycle` opacity loops, 720 ms, 180 ms clockwise stagger, stops sampled from `--ease-in-out` (`motion::spin_cell`)")
s("spin", "done", "sending", "replaced by the 2×2 `parts::spinner`, the canvas's loader (the SVG ring is a send-states board demo)")
s("pl", "done", "sign-in waiting", "`parts::live_label` + `motion::PULSE_WAITING` (1.6 s, .35)")
s("blink", "done", "focused text field", "Rune's native caret blink (system rate, solid while typing and under Reduce Motion), tinted `--color-accent` with `caret_color`")
s("livepulse pulseDot pulsedot livep okpulse apipulse cmpupulse recdot", "done", "live / checking", "`motion::looped` with the `PULSE_*` beats (opacity to .35–.48 on `--ease-in-out`)")
s("stbp sync-glow", "done", "syncing / backfill", "status-bar dot: `motion::SYNC_GLOW` (opacity 1↔.30, scale 1↔.85, 1.2 s)")
s("qpulse", "done", "offline", "status-bar dot: `motion::PULSE_QUEUE` (2.2 s, .3)")
s("progpulse mshpulse onb-arow-shimmer", "done", "progress", "`motion::PULSE_PROGRESS` (1.8 s)")
s("sk-sweep st-shimmer", "done", "first sync", "`parts::skeleton_row` / `parts::bone`: `LoopSpec::slide` −100 %→220 %, 1.65 s, `--ease-in-out`, 120 ms row stagger")
s("st-prog-sweep", "done", "indeterminate progress", "`parts::progress_sweep`: 30 % segment, `LoopSpec::slide` −110 %→340 %, 1.35 s")
s("nib-glow", "done", "empty list", "`motion::NIB_GLOW` plays once on the mark in the empty list (`motion::once_if_active`)")
s("zero-in", "done", "empty list", "`motion::rise(6)` over 380 ms, 90 ms stagger (`enter_delay`)")
s("dotpulse", "done", "loading", "covered by the spinner (the dot wave is a loading-board alternative)")

# ── Inbox triage (motion-02) ─────────────────────────────────────────
s("arch-slide", "done", "e / # / v", "list `child_exit(Transition::offset(-24, 0))` over `--dur-row` on `--ease-out`: the row slides 24 pt left and fades")
s("arch-collapse snz-collapse", "done", "e / h / # / v", "the growth stack closes the gap on its spring as the row leaves flow (`pop_layout`)")
s("arch-toast", "done", "archive / delete / move / snooze", "`ui::toast`: \"Archived · Stripe  Undo ⌘Z  5s\" rises 8 pt and fades in over `--dur-pane` at t+140 ms, drops on exit; Undo takes it back")
s("toastin", "done", "toasts", "`motion::rise(8)` over 240 ms on the triage toast; the send toasts follow in the compose PR")
s("snz-fold", "done", "snooze", "row exits toward the toolbar clock: `Transition::offset(48,-42)` + scale .9 (Rune floors exit scale at .9; the canvas folds to .16)")
s("snz-clock snz-ring", "done", "snooze", "toolbar clock pops 1.12× (`ease-pop` `Sequence`), accent ring scales .88→1.4 and fades")
s("dot-shrink udot-pop pop", "done", "u", "unread dot: read scales 1→0 on `--ease-out`; unread pops 0→1.18→1 on `--ease-pop` (`Sequence`, keyed by the action)")
s("sender-dim subject-dim", "done", "u", "sender weight/colour and subject colour cross-fade over `--dur-row` (colour springs)")
s("star-pop star-rays", "done", "s", "star: 0.84 press → 1.15 fill peak → 1 (`Sequence`); four rays scale .65→1.32 and fade; unstar 120 ms flat")
s("kbd-tap kbd-hit j-tap k-tap", "done", "key shortcuts", "these show a key being struck in the spec boards; in the app every keycap sinks 1 pt when pressed (`parts::kbd`). The onboarding shortcuts tour that animates keys by itself is package Onboarding's")
s("rowin", "done", "rows arrive", "virtual list rows new in a commit (undo, new mail) rise 4 pt and fade over 240 ms (`motion::rise`) as the stack opens; never on scroll remounts or the first frame")
s("jk-slide", "done", "j / k / click", "one selection plane glides between rows: a `matched` element in the selected row, `matched_in_place`, `--dur-row` spring")
s("arrive-row arrive-flash", "done", "new mail", "`AppState::reload_arrivals` marks rows a sync brought in at the top: they drop in from −10 pt under a 2 pt accent hairline that fades over 600 ms (`ARRIVE_FLASH`) and the list glides to the top. The sample plays it on F12")
s("drag-lift dragfloat dropglow", "done", "drag to folder", "row drag lifts with `motion::haptic::DRAG_LIFT`, floating card bobs via `motion::DRAG_FLOAT` (2.6 s, -3 pt), active sidebar drop folder pulses via `motion::DROP_GLOW` (1.8 s)")

# ── Reply and send (motion-03) ───────────────────────────────────────
s("winin", "done", "c / r / a / f", "`motion::window_in`: compose rises 8 pt from .985 over 240 ms as the scrim fades 200 ms")
s("cmp-grow cmp-extra", "done", "quick reply, Cc", "reader docked slot wraps resting bar and inline composer in a growth stack with `fold_glide(spring(PANE))` so quick reply expands upward from its bottom edge; Cc/Bcc rows in compose, inline reply and focus mode enter with `.enter(rise(4.0), ROW)`")
s("popin popup", "done", "From / send later", "`motion::menu_in` (−4 pt) on the From menu, `motion::menu_up` (+6 pt) on send-later")
s("subin", "done", "palette submenu", "`ui::palette::submenu_panel`: slides from −8 pt X at scale 0.98 (origin 0% 20%) over 200 ms on `--ease-out`, 60 ms after the palette (`enter_delay(0.06)`)")
s("slot-roll dot-crossfade acct-hi-1 acct-hi-2 acct-hi-3", "done", "picking From", "the From address rolls through a clipped slot (`Transition::roll`, up for a later identity, down for an earlier), the account dot's colour cross-fades, the option highlight eases; one trackpad detent per step")
s("sig-roll", "done", "picking From", "signature block, auto chip, forward footer chip, compose bottom-bar signature button and focus-mode signature roll through clipped slots (`Transition::roll`) in step with the From slot")
s("send-lift", "done", "send", "the compose window lifts 8 pt and fades as it sends (`motion::window_in`'s exit), its scrim fading with it")
s("send-toast-rise undo-toast-out", "done", "send / undo", "the undo-send toast rises 8 pt in as the window lifts away, and drops 8 pt as it goes")
s("ring-drain drain", "done", "undo window", "`motion::ring`: the arc round the count drains clockwise from 12 o'clock with the undo window; the count rolls each second")
s("undo-composer-in undo-chip-in", "done", "undo send", "`motion::window_rewind`: the composer comes back down from −8 pt; the DRAFT RESTORED chip rises 4 pt and stays until the draft is edited")
s("chk", "done", "sent", "`motion::draw_on`: the tick in the sent toast draws on")
s("sendpulse", "done", "sending", "`ui::compose::inline::sending_inline_slot`: pulses the accent sending hairline with `motion::looped(..., motion::PULSE_SEND)` (2.2 s ease-in-out opacity to 0.72)")

# ── Panes and navigation (motion-04) ─────────────────────────────────
s("thread-in thread-prev", "done", "open / j / k", "the reader's article is keyed by message: the new one rises 6 pt and fades in over 240 ms while the old one fades out in 120 ms; the HTML webview follows the slot")
s("sb-width sb-inner", "done", "toggle sidebar", "⌘\\ collapses the sidebar to the 56 pt icon rail (package A, `inbox-08`): the column's width springs 240→56 (`spring(PAGE)`, `width_leads`) and the list and reader take the room")
s("fm-sb fm-list fm-badge", "done", "focus / reading mode", "Reading mode (`⌘⇧R`) and Focus mode keep sidebar and message list mounted inside the inbox shell at width 0 (`spring(PAGE)`, `width_leads`, opacity `--ease-in-out`) so both panes tuck out and glide back around the centered 680 pt column; the mode badge enters with `motion::rise(-4.0)` over `--dur-pane`")
s("pal-scrim scrimin", "done", "⌘K, sheets", "scrim opacity 0→1 over 200 ms, out 120 ms")
s("pal-dialog palin", "done", "⌘K", "palette `motion::lift(-6, .98)` over 160 ms from the top third, out 120 ms")
s("sheetin", "done", "?, sheets", "`motion::lift(-8, .985)` over 240 ms")
s("hudin", "done", "menus", "`motion::menu_in`: move and snooze pickers lift −4 pt from .985 over 160 ms; package D's ⌘0–8 HUD uses `lift(-6, .975)`")
s("panein", "done", "settings section", "settings page rises 4 pt and fades over 240 ms, keyed by section")
s("cardin", "done", "sheets and cards", "`motion::sheet_in` on the limit, sign-out and device-approval sheets")
s("tipin", "done", "tooltips", "Rune tooltips (`help`) fade and slide 4 pt")
s("mpop", "done", "menus", "anchored menus `motion::menu_in`; native macOS context menus animate themselves (package G)")
s("treein chipin", "done", "filter chips", "chip fill/border cross-fade; account rows rise 3 pt")
s("dockin", "done", "bulk select / minimized drafts", "the floating bulk action bar rises 8 pt and fades in over `--dur-row` (`motion::rise(8)`); minimized draft pills (`ui::compose::docked_pills`) rise 10 pt and fade over 220 ms")
s("warnin bnrin qin coachin panelin", "done", "banners", "banners and notices rise in (`rise(±3–6)`, 220–280 ms); offline banner uses `bnrin`")
s("progin", "done", "reading mode", "`ui::reading_mode::titlebar`: 2 pt accent progress hairline draws 0 → scroll_pct over 500 ms on `--ease-out` (`Transition::draw`) on enter and springs on scroll (`spring(HERO)`)")
s("sumin", "done", "thread summary", "`ui::ai::summary_card` (I, on-device): drops 3 pt and fades over `--dur-pane` (`motion::rise(-3.0)`)")
s("heroin bargrow", "done", "morning briefing", "`ui::inbox::briefing::card` (A): the card drops in from −6 pt over 280 ms; each account's bar springs to its width; I's on-device paragraph rises 4 pt into its slot")

# ── Micro-interactions (motion-05) ───────────────────────────────────
s("btn-press", "done", "press", "`press_scale(0.98)` on every button, `--dur-fast` down and up")
s("hov-1 hov-2 hov-3", "done", "hover", "`hover_motion_within` on the root: fills ease in 120 ms, out 180 ms")
s("kbd-depress", "done", "keycap press", "`parts::kbd`: a pressed keycap sinks 1 pt into its lip (`press_offset`)")
s("tgl-track tgl-knob-move lbl-on lbl-off", "done", "toggle", "`parts::toggle`: the knob is an `offset` springing 0↔14 pt over `--dur-row`, the track's colour eases with it, a press dips it to .96; on/off labels beside a toggle are package E's to ease with `.motion(spring(ROW))`")
s("chk-box chk-draw", "done", "checkbox", "the recovery-key checkbox: the box fill eases over `--dur-row` and the tick draws on (`motion::draw_on`)")
s("check-icon copy-icon", "done", "copy", "`parts::copy_button` (sign-in link, recovery key): the copy glyph shrinks to .65 and fades as a tick pops in on `--ease-pop`, the label rolls to Copied, and it turns back after 1.4 s (`COPIED_HOLD`)")
s("tick-1 tick-2", "done", "counts change", "`parts::rolling_number`: each digit rolls in its own clipped slot (up when the count grows, down when it shrinks); the list header and Unread chip counts use it. Package A/F can use it on the backfill counts")

# ── Onboarding moments (motion-06) ───────────────────────────────────
s("prov-ring-draw prov-logo-out prov-check-pop", "done", "mailbox connected", "the new mailbox's sidebar row: its dot shrinks out as a ring draws on from 12 o'clock and a tick pops 1.12× on `--ease-pop`, then the dot returns (`motion::connected_badge`); the onboarding accounts step's synced mark draws and pops the same way and stays (`motion::verified_badge`)")
s("sync-bar-1 sync-bar-2 sync-bar-3", "done", "backfill", "the coverage bar under the list header springs to each new fraction on `spring(PAGE)`; an indeterminate sweep shows before the server count is known")
s("stepup stepdown archivego composelift cmdpop", "done", "shortcuts tour", "`ui/onboarding/tour.rs`: pressing a key replays its card's demo once (`motion::once` keyed by the press count): highlight steps ±34 pt, archived row slides out, compose and palette lift in")
s("flow-dash wireflow", "done", "welcome hero", "`ui/onboarding/welcome.rs`: a curved hairline bezier from each mailbox to the list's middle, and over it the account hue in 5/5 pt dashes marching inward at 6.25 pt/s (`motion::marching_dashes`: eight phase copies cross-faded on the wall clock); rows stagger in 140 ms apart")
s("pkt-travel", "done", "welcome hero", "envelopes ride four of the wires to the hub every 3.6 s, staggered a quarter apart, fading in and out at the ends (`motion::travel_beats` along the sampled bezier)")
s("inbox-pulse", "done", "welcome hero", "the unified list's edge brightens with an accent ring each time an envelope lands (`motion::looped_shadow`, 3 s)")
s("conv-settled-up conv-settled-dn conv-mid-up conv-mid-dn conv-high-up conv-high-dn", "done", "onboarding accounts", "every mailbox's dot starts on its own rail off the y = 0 hairline and settles onto it over 600 ms with a 35 ms wave (`motion::converge`), above the accounts list")
s("oauthslide dashflow", "later", "Google OAuth", "skipped: Gmail is coming soon (waiting on Google's review)")
s("routehop", "done", "accounts added", "`ui/onboarding/setup.rs`: the routing arrow hops 3 pt (`motion::looped`, 2.4 s)")
s("recpulse", "done", "shortcut recorder", "`ui::settings::keyboard`: `motion::looped` pulse on the recording badge and dot")

# ── Haptics and sound (motion-07) ────────────────────────────────────
s("wave-sent wave-mail wave-err h-pulse", "done", "haptics", "the waveforms illustrate the haptics, now played through `motion::haptic`: sent `levelChange`, snooze and undo send `generic`, each From step `alignment`, drag lift `alignment`, drop target `levelChange`, an error a double `generic` 140 ms apart; notification sounds configurable in Settings > Notifications")

# ── Spec boards, marketing, brand ────────────────────────────────────
s("puck-out puck-inout puck-linear pop-loop tap-pulse bar-120 bar-180 bar-240 bar-320 bar-600 rm-default rm-reduced", "n/a", "spec board", "curve and duration demonstrations; the tokens they show are `motion::*`, and Reduce Motion is honoured")
s("flow fadeUp fadeIn routePulse keyGlow", "n/a", "marketing", "pentelic.ai marketing pages, not the app")
s("fadein fin fadeup", "done", "panels", "`motion::rise(4–6)` / `pane_in` on settings panes, the empty list (`zero-in`) and the reader; search results (package D) use the same")
s("bannerin bslide dropin", "n/a", "macOS", "macOS notification banners and the menu bar extra are drawn by the system")


# What has shipped. A "done" plan above that isn't here yet shows as "todo".
IMPLEMENTED = set("""
st-spin-cell spin pl blink livepulse pulseDot pulsedot livep okpulse apipulse cmpupulse recdot
stbp sync-glow qpulse progpulse mshpulse onb-arow-shimmer sk-sweep st-shimmer st-prog-sweep
nib-glow zero-in dotpulse btn-press hov-1 hov-2 hov-3
arch-slide arch-collapse snz-collapse arch-toast toastin snz-fold snz-clock snz-ring dot-shrink udot-pop pop
sender-dim subject-dim star-pop star-rays rowin jk-slide
thread-in thread-prev sb-width sb-inner pal-scrim scrimin pal-dialog palin sheetin hudin panein cardin
winin popin popup mpop
send-lift send-toast-rise undo-toast-out ring-drain drain undo-composer-in undo-chip-in chk
slot-roll dot-crossfade acct-hi-1 acct-hi-2 acct-hi-3 wave-sent wave-mail wave-err h-pulse
tgl-track tgl-knob-move lbl-on lbl-off chk-box chk-draw check-icon copy-icon tick-1 tick-2
kbd-depress kbd-tap kbd-hit j-tap k-tap arrive-row arrive-flash fadein fin fadeup
prov-ring-draw prov-logo-out prov-check-pop sync-bar-1 sync-bar-2 sync-bar-3
stepup stepdown archivego composelift cmdpop pkt-travel wireflow routehop coachin panelin
flow-dash inbox-pulse conv-settled-up conv-settled-dn conv-mid-up conv-mid-dn conv-high-up conv-high-dn
chipin dockin popin treein tipin heroin bargrow sb-width
winin popin popup chk drain dockin sendpulse warnin toastin fadein cmp-grow cmp-extra
recpulse
sumin
drag-lift dragfloat dropglow
qin bnrin
subin sig-roll fm-sb fm-list fm-badge progin
""".split())


def status(name):
    st, trig, how = STATUS.get(name, ("todo", "", ""))
    if st == "done" and name not in IMPLEMENTED:
        st = "todo"
    return st, trig, how


# Who builds the screen a frame belongs to (docs/DESIGN-AUDIT.md "Work packages"). A package
# that builds a screen wires that screen's animations with `motion::*`; "Motion" rows are the
# motion agent's, on screens that already exist.
PACKAGE = [
    ("motion-", "Motion"), ("account-02", "Motion"), ("states-06", "Motion"), ("states-01", "Motion"),
    ("inbox-unified", "Motion"), ("inbox-01", "H"), ("inbox-09", "A/I"), ("inbox-", "A"),
    ("reading-07", "I"), ("reading-02", "C"), ("reading-03", "C"), ("reading-04", "C"), ("reading-08", "C/H"), ("reading-", "B"),
    ("compose-07", "C/H"), ("compose-", "C"), ("command-07", "D/H"), ("command-", "D"), ("states-07", "D"),
    ("settings-04", "G"), ("settings-09", "E/H"), ("settings-", "E"), ("account-07-plan-limit-sheet-light", "H"),
    ("account-01-welcome-sign-in-light", "H"), ("account-05-settings-account-light", "H"), ("account-", "E"),
    ("states-08", "G"), ("states-09", "G"), ("states-02", "Motion"), ("states-", "F"),
    ("onboarding-", "Onboarding"), ("marketing-", "web"), ("brand-", "brand"), ("brief-", "brand"),
    ("components/", "shared"),
]


def package(frame):
    for prefix, pkg in PACKAGE:
        if frame.startswith(prefix.rstrip("/")) or frame.startswith(prefix):
            return pkg
    return "?"


def styles(path):
    t = open(path).read()
    if path.endswith(".css"):
        return t
    return "\n".join(re.findall(r"<style[^>]*>(.*?)</style>", t, flags=re.S))


def frame_name(path):
    name = os.path.basename(path).rsplit(".", 1)[0]
    return ("components/" + name) if path.endswith(".css") else name


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--designs", default=os.path.join(os.path.dirname(__file__), "..", "..", "designs"))
    ap.add_argument("--out", default=os.path.join(os.path.dirname(__file__), "..", "docs", "MOTION.md"))
    a = ap.parse_args()
    files = sorted(glob.glob(os.path.join(a.designs, "*.html"))) + sorted(glob.glob(os.path.join(a.designs, "components", "*.css")))
    kf = collections.OrderedDict()
    for f in files:
        css = styles(f)
        for m in re.finditer(r"@keyframes\s+([\w-]+)\s*\{((?:[^{}]*\{[^{}]*\})*[^{}]*)\}", css):
            e = kf.setdefault(m.group(1), {"frames": [], "uses": []})
            e["frames"].append(frame_name(f))
        for m in re.finditer(r"([^{}]+)\{([^{}]*animation[^{}]*)\}", css):
            sel = re.sub(r"\s+", " ", m.group(1)).strip().split(",")[0][-40:]
            for decl in re.findall(r"animation\s*:\s*([^;]+)", m.group(2)):
                for part in decl.split(","):
                    toks = part.split()
                    if toks and toks[0] in kf:
                        kf[toks[0]]["uses"].append((sel, " ".join(toks[1:])))
    in_frames = [k for k, v in kf.items() if any(os.path.exists(os.path.join(a.designs, f + ".html")) for f in v["frames"])]
    counts = collections.Counter(status(k)[0] for k in kf)
    rows = []
    for k, v in kf.items():
        st, trig, how = status(k)
        frames = sorted(set(v["frames"]))
        fr = ", ".join(frames[:3]) + (f" +{len(frames) - 3}" if len(frames) > 3 else "")
        sel, timing = (v["uses"][0] if v["uses"] else ("", ""))
        timing = timing.replace("var(--ease-out)", "ease-out").replace("var(--ease-in-out)", "ease-in-out").replace("cubic-bezier(0.32,0.72,0,1)", "ease-out").replace("cubic-bezier(0.65,0,0.35,1)", "ease-in-out")
        timing = timing.replace("cubic-bezier(0.32", "ease-out").replace("cubic-bezier(0.65", "ease-in-out")
        owners = sorted({package(f) for f in frames})
        if st == "done" or "Motion" in owners:
            owner = "Motion"
        else:
            owner = ", ".join(o for o in owners if o not in ("web", "brand")) or ", ".join(owners)
        rows.append(f"| `{k}` | {fr} | `{sel.strip()}` | {timing.strip()} | {trig} | {owner} | **{st}** | {how} |")
    total = len(kf)
    with open(a.out, "w") as o:
        o.write(f"""# Motion

Every animation in the Doop canvas (`AuTr-Z_6FV`, mirrored in `../designs`), and how Penmail
implements it. Generated by `scripts/motion-inventory.py` from the frames' `@keyframes` and the
component CSS; the status column is kept in that script.

**{total} keyframes** ({len(in_frames)} in frames, the rest in component CSS):
**{counts['done']} done**, {counts['later']} waiting on a surface the app doesn't have yet,
{counts['n/a']} not app motion (spec-board demonstrations, marketing pages, system-drawn UI),
{counts['todo']} todo.

## Tokens (`app/penmail/src/motion.rs`)

| Token | Value | Used for |
|---|---|---|
| `--dur-fast` `motion::FAST` | 120 ms | hover, press, keycap tap |
| `--dur-row` `motion::ROW` | 180 ms | archive slide and collapse, J/K highlight, toggles |
| `--dur-pane` `motion::PANE` | 240 ms | thread pane, quick reply, undo toast, sheets |
| `--dur-page` `motion::PAGE` | 320 ms | sidebar collapse, focus panes, staggered rows |
| `--dur-hero` `motion::HERO` | 600 ms | onboarding heroes |
| `--ease-out` `motion::EASE_OUT` | `cubic-bezier(.32,.72,0,1)` | the default: rows, toasts, palette, hover |
| `--ease-in-out` `motion::EASE_IN_OUT` | `cubic-bezier(.65,0,.35,1)` | sidebar, focus panes, pulses, crossfades |
| `--ease-pop` `motion::EASE_POP` | `cubic-bezier(.34,1.56,.64,1)` | micro only: unread dot, star, verified check |
| `motion::spring(d)` | critically damped, 0.68 × d | retargetable motion (selection, widths, panes) that lands like `--ease-out` |
| exits | 75 % of the entrance | palette closes in 120 ms after a 160 ms open |

**Reduce Motion.** Rune reads System Settings › Accessibility › Display › Reduce motion and
re-renders when it changes: travel, scale and size land at once, opacity and colour cross-fade
(Rune's `REDUCED_FADE`), loops hold a calm pose (the spinner holds its first cell lit, pulses
hold full). `PENMAIL_REDUCE_MOTION=1` forces it, for recording the reduced variant.

**Principles (motion-01).** React inside 120 ms; never block queued input (every handler
commits at once, motion runs on the render thread, `E E E` archives three rows); containers
never overshoot, only micro icons under 16 pt do; animate transform and opacity only; idle loops
run only while the window is key (holding their Reduce Motion calm pose otherwise), and the
inbox-zero nib plays once.

## Recordings

`docs/motion/*.mp4` (and a GIF where it stays small), recorded headless on Rune's virtual clock
with sample data: `loader`, `archive`, `archive-undo`, `snooze`, `star`, `read-unread`, `jk`,
`thread`, `palette`, `sidebar`, `compose`, and the reduced-motion variants (`*-reduced`).
Regenerate with `scripts/motion-clips.sh [name]`.

## Every keyframe

The checklist. **Status**: `done` shipped; `todo` planned (the Implementation column says how);
`later` waits for a screen the app doesn't have yet; `n/a` isn't app motion. **Owner**: the
work package building that screen (docs/DESIGN-AUDIT.md), or Motion. A package building a screen
wires its rows here with `motion::*` (durations, curves, `rise`/`lift`, `Enter::enter`, loops)
and flips the status in `scripts/motion-inventory.py`.

How to wire a row: an overlay that enters is `.enter(motion::lift(-6.0, 0.98), 0.16)`; a row or
panel is `.enter(motion::rise(4.0), motion::PANE)`; a pulse is `motion::looped(el, motion::PULSE_*)`;
a busy state is `parts::spinner(key, Spin::Sm, colour)`; a value that retargets springs with
`.frame_motion(motion::spring(motion::ROW))`; a pop is a `Sequence` of `Beat`s on
`motion::EASE_POP`. Rune handles Reduce Motion for all of these.

| Keyframes | Frames | Applies to | Timing | Trigger | Owner | Status | Implementation |
|---|---|---|---|---|---|---|---|
""")
        o.write("\n".join(rows) + "\n")
    print(f"{a.out}: {total} keyframes, {dict(counts)}")


if __name__ == "__main__":
    main()
