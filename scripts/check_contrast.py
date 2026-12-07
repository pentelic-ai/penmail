#!/usr/bin/env python3
"""WCAG AA contrast check over theme.rs + static gate banning low-contrast tokens on text.

Checks:
1. Every text token (muted, text, emphasis, ink, accent, success, warning, danger) in both
   Ink::dark() and Ink::light() (and their Increase Contrast variants) has WCAG 2.1 contrast
   >= 4.5:1 against bg, surface, and subtle. Also verifies on_ink on ink >= 4.5:1.
2. No UI text, label, placeholder, or text Span in app/penmail/src/ui/** uses `.icon` or
   `.border_strong` as its colour.
"""

from __future__ import annotations

import glob
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
THEME_PATH = os.path.join(ROOT, "app/penmail/src/theme.rs")
UI_GLOB = os.path.join(ROOT, "app/penmail/src/ui/**/*.rs")

MIN_RATIO = 4.5
SURFACES = ("bg", "surface", "subtle")
TEXT_TOKENS = ("muted", "text", "emphasis", "ink", "accent", "success", "warning", "danger")
FORBIDDEN_TEXT_TOKENS = re.compile(r"\b[a-zA-Z_][a-zA-Z0-9_]*\.(icon|border_strong)\b")


def hex_to_rgb(code: str) -> tuple[float, float, float]:
    h = code.lstrip("#")
    return (int(h[0:2], 16) / 255.0, int(h[2:4], 16) / 255.0, int(h[4:6], 16) / 255.0)


def rel_luminance(code: str) -> float:
    def linear(v: float) -> float:
        return v / 12.92 if v <= 0.04045 else ((v + 0.055) / 1.055) ** 2.4

    r, g, b = hex_to_rgb(code)
    return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)


def contrast_ratio(fg: str, bg: str) -> float:
    l1, l2 = rel_luminance(fg), rel_luminance(bg)
    if l1 < l2:
        l1, l2 = l2, l1
    return (l1 + 0.05) / (l2 + 0.05)


def extract_palette(src: str, fn_name: str) -> dict[str, str]:
    m = re.search(rf"pub fn {fn_name}\(\)\s*->\s*Self\s*\{{(.*?)\n    \}}", src, re.S)
    if not m:
        raise RuntimeError(f"Could not locate `pub fn {fn_name}()` in {THEME_PATH}")
    body = m.group(1)
    tokens: dict[str, str] = {}
    for km in re.finditer(r"(\w+):\s*c\(\"(#?[0-9A-Fa-f]{6})\"\)(?!\.alpha)", body):
        tokens[km.group(1)] = km.group(2)
    return tokens


def check_theme_palettes(verbose: bool) -> list[str]:
    src = open(THEME_PATH, encoding="utf-8").read()
    dark = extract_palette(src, "dark")
    light = extract_palette(src, "light")
    palettes = [
        ("dark", dark),
        ("light", light),
        ("dark+increased-contrast", {**dark, "border": dark["border_strong"], "muted": dark["text"]}),
        ("light+increased-contrast", {**light, "border": light["border_strong"], "muted": light["text"]}),
    ]
    errors: list[str] = []
    for name, pal in palettes:
        for req in (*SURFACES, *TEXT_TOKENS, "on_ink"):
            if req not in pal:
                errors.append(f"{name}: missing token `{req}` in theme.rs")
        if errors:
            continue
        for fg_name in TEXT_TOKENS:
            for bg_name in SURFACES:
                ratio = contrast_ratio(pal[fg_name], pal[bg_name])
                if verbose:
                    status = "ok" if ratio >= MIN_RATIO else "FAIL"
                    print(f"  [{status}] {name:24s} {fg_name:10s} ({pal[fg_name]}) on {bg_name:7s} ({pal[bg_name]}): {ratio:.2f}:1")
                if ratio < MIN_RATIO:
                    errors.append(
                        f"{name}: `{fg_name}` ({pal[fg_name]}) on `{bg_name}` ({pal[bg_name]}) = {ratio:.2f}:1 (< {MIN_RATIO}:1)"
                    )
        on_ink_ratio = contrast_ratio(pal["on_ink"], pal["ink"])
        if verbose:
            print(f"  [{'ok' if on_ink_ratio >= MIN_RATIO else 'FAIL'}] {name:24s} {'on_ink':10s} ({pal['on_ink']}) on {'ink':7s} ({pal['ink']}): {on_ink_ratio:.2f}:1")
        if on_ink_ratio < MIN_RATIO:
            errors.append(
                f"{name}: `on_ink` ({pal['on_ink']}) on `ink` ({pal['ink']}) = {on_ink_ratio:.2f}:1 (< {MIN_RATIO}:1)"
            )
    return errors


def match_paren(src: str, open_idx: int) -> int:
    depth = 0
    in_str = False
    escape = False
    i = open_idx
    n = len(src)
    while i < n:
        ch = src[i]
        if in_str:
            if escape:
                escape = False
            elif ch == "\\":
                escape = True
            elif ch == '"':
                in_str = False
        else:
            if ch == '"':
                in_str = True
            elif ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
                if depth == 0:
                    return i
        i += 1
    return n - 1


def strip_comments(src: str) -> str:
    # Preserve line numbers by replacing comment bodies with spaces.
    def repl(m: re.Match[str]) -> str:
        text = m.group(0)
        if text.startswith('"'):
            return text
        return re.sub(r"[^\n]", " ", text)

    pattern = re.compile(r'"(?:\\.|[^"\\])*"|//[^\n]*|/\*.*?\*/', re.S)
    return pattern.sub(repl, src)


def line_of(src: str, idx: int) -> int:
    return src.count("\n", 0, idx) + 1


def check_ui_sources() -> list[str]:
    errors: list[str] = []
    # Match call heads that render text or labels or placeholders.
    call_re = re.compile(r"(?<![A-Za-z0-9_])(text|label|Span::new)\s*\(|\.(placeholder)\s*\(")

    for path in sorted(glob.glob(UI_GLOB, recursive=True)):
        rel = os.path.relpath(path, ROOT)
        raw = open(path, encoding="utf-8").read()
        src = strip_comments(raw)
        lines = raw.splitlines()

        for m in call_re.finditer(src):
            kind = m.group(1) or m.group(2)
            open_paren = src.find("(", m.start())
            close_paren = match_paren(src, open_paren)
            args = src[open_paren + 1 : close_paren]

            if kind in ("label", "placeholder"):
                # label(str, color) or .placeholder(str, color)
                # Ensure `label(...)` is the free function, not `.label(...)` accessibility method.
                if kind == "label":
                    prev_non_ws = m.start() - 1
                    while prev_non_ws >= 0 and src[prev_non_ws].isspace():
                        prev_non_ws -= 1
                    if prev_non_ws >= 0 and src[prev_non_ws] == ".":
                        continue
                bad = FORBIDDEN_TEXT_TOKENS.search(args)
                if bad:
                    ln = line_of(src, open_paren + 1 + bad.start())
                    errors.append(f"{rel}:{ln}: `{kind}(...)` uses forbidden low-contrast token `{bad.group(0)}`")
            else:
                # `text(...)` or `Span::new(...)`: follow chained `.method(...)` calls until chain breaks.
                pos = close_paren + 1
                n = len(src)
                while pos < n:
                    ws = pos
                    while ws < n and src[ws].isspace():
                        ws += 1
                    if ws >= n or src[ws] != ".":
                        break
                    meth_m = re.match(r"\.([A-Za-z_][A-Za-z0-9_]*)\s*\(", src[ws:])
                    if not meth_m:
                        break
                    meth = meth_m.group(1)
                    m_open = ws + meth_m.end() - 1
                    m_close = match_paren(src, m_open)
                    if meth == "color":
                        color_args = src[m_open + 1 : m_close]
                        bad = FORBIDDEN_TEXT_TOKENS.search(color_args)
                        if bad:
                            ln = line_of(src, m_open + 1 + bad.start())
                            errors.append(
                                f"{rel}:{ln}: `{kind}(...).color(...)` uses forbidden low-contrast token `{bad.group(0)}`: {lines[ln - 1].strip()}"
                            )
                    pos = m_close + 1

        # Also catch helper variables assigned `.icon` or `.border_strong` for text/label colors.
        # Specific check for known color-assignment idioms used on text (e.g. `status_col`, `count_color`, `fg`).
        var_re = re.compile(r"\b(count_color|status_col)\s*=\s*[^;]+;", re.S)
        for vm in var_re.finditer(src):
            bad = FORBIDDEN_TEXT_TOKENS.search(vm.group(0))
            if bad:
                ln = line_of(src, vm.start() + bad.start())
                errors.append(f"{rel}:{ln}: text colour variable `{vm.group(1)}` uses `{bad.group(0)}`")

    return errors


def main() -> int:
    verbose = "--verbose" in sys.argv or "-v" in sys.argv
    theme_errs = check_theme_palettes(verbose)
    ui_errs = check_ui_sources()
    all_errs = theme_errs + ui_errs
    if all_errs:
        print(f"contrast check FAILED ({len(theme_errs)} theme, {len(ui_errs)} UI text violations):", file=sys.stderr)
        for err in all_errs:
            print(f"  - {err}", file=sys.stderr)
        return 1
    print("contrast check ok: all theme text tokens >= 4.5:1 on bg/surface/subtle (dark, light, increased contrast); 0 forbidden text tokens in ui/**")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
