#!/usr/bin/env python3
"""Adds one release to a Sparkle appcast (or starts one), newest first.

    python3 scripts/appcast.py --appcast appcast.xml --version 0.1.0-beta.1 --build 42 \
        --channel beta --url https://…/Penmail-0.1.0-beta.1.dmg --length 12345 \
        --ed-signature 'base64…' --notes notes.md --link https://…/releases/tag/v0.1.0-beta.1

The enclosure's EdDSA signature comes from Sparkle's `sign_update`. The file is written
unsigned: scripts/release.sh signs the whole feed with `sign_update` afterwards (the app sets
SURequireSignedFeed); the feed is rebuilt from its items, so an earlier signature and its
warning comment (which no longer match) are dropped. An item with the same build number is replaced. Release notes are embedded as
Markdown (Sparkle 2.9+), so the feed signature covers them too.
"""

import argparse
import email.utils
import re
import sys
from pathlib import Path
from xml.sax.saxutils import escape

SPARKLE_NS = "http://www.andymatuschak.org/xml-namespaces/sparkle"
MIN_SYSTEM = "15.0.0"
KEEP = 20

HEADER = f"""<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="{SPARKLE_NS}" xmlns:dc="http://purl.org/dc/elements/1.1/">
    <channel>
        <title>{{title}}</title>
        <link>{{feed}}</link>
        <description>Penmail updates</description>
        <language>en</language>
"""
FOOTER = """    </channel>
</rss>
"""

ITEM_RE = re.compile(r"[ \t]*<item>.*?</item>\n?", re.S)
VERSION_RE = re.compile(r"<sparkle:version>([^<]+)</sparkle:version>")


def item(a, notes: str) -> str:
    channel = f"\n            <sparkle:channel>{escape(a.channel)}</sparkle:channel>" if a.channel != "stable" else ""
    cdata = notes.replace("]]>", "]]]]><![CDATA[>")
    return f"""        <item>
            <title>Penmail {escape(a.version)}</title>
            <link>{escape(a.link)}</link>
            <pubDate>{email.utils.formatdate(usegmt=True)}</pubDate>
            <sparkle:version>{escape(a.build)}</sparkle:version>
            <sparkle:shortVersionString>{escape(a.version)}</sparkle:shortVersionString>
            <sparkle:minimumSystemVersion>{MIN_SYSTEM}</sparkle:minimumSystemVersion>{channel}
            <description sparkle:format="markdown"><![CDATA[{cdata}]]></description>
            <enclosure url="{escape(a.url)}" length="{int(a.length)}" type="application/octet-stream" sparkle:edSignature="{escape(a.ed_signature)}"/>
        </item>
"""


def main() -> int:
    p = argparse.ArgumentParser()
    for name in ("appcast", "version", "build", "channel", "url", "length", "ed_signature", "notes", "link"):
        p.add_argument("--" + name.replace("_", "-"), required=True)
    p.add_argument("--title", default="Penmail")
    p.add_argument("--feed-url", default="https://pentelic.ai/penmail/appcast.xml")
    a = p.parse_args()
    if a.channel not in ("stable", "beta"):
        sys.exit("channel must be stable or beta")
    if not a.build.isdigit():
        sys.exit("build must be a whole number")

    path = Path(a.appcast)
    old = path.read_text() if path.exists() else ""
    items = [m.group(0) for m in ITEM_RE.finditer(old)]
    items = [i for i in items if (VERSION_RE.search(i) or [None, None])[1] != a.build]
    items.insert(0, item(a, Path(a.notes).read_text().strip() + "\n"))

    def build_of(i):
        m = VERSION_RE.search(i)
        return int(m.group(1)) if m and m.group(1).isdigit() else -1

    items.sort(key=build_of, reverse=True)
    out = HEADER.format(title=escape(a.title), feed=escape(a.feed_url)) + "".join(i if i.endswith("\n") else i + "\n" for i in items[:KEEP]) + FOOTER
    path.write_text(out)
    print(path)
    return 0


if __name__ == "__main__":
    sys.exit(main())
