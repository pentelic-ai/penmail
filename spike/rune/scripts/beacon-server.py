#!/usr/bin/env python3
"""Logs every request to 127.0.0.1:8765 so the reader's 'no network' claim is observable.

The hostile sample (samples/03-hostile.html) points an <img>, an <iframe>, a CSS background,
a stylesheet, a <script src>, a fetch() and a form at this server. With the reader's
protections on, the log stays empty. With PENMAIL_READER_UNSAFE=1 (control run) it fills.

    python3 scripts/beacon-server.py shots/beacon.log
"""
import http.server
import sys
import time

LOG = sys.argv[1] if len(sys.argv) > 1 else "beacon.log"


class Handler(http.server.BaseHTTPRequestHandler):
    def _hit(self):
        with open(LOG, "a") as f:
            f.write(f"{time.strftime('%H:%M:%S')} {self.command} {self.path} ua={self.headers.get('User-Agent', '')[:60]}\n")
        self.send_response(200)
        self.send_header("Content-Type", "image/gif" if self.path.endswith(".gif") else "text/plain")
        self.end_headers()
        self.wfile.write(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;" if self.path.endswith(".gif") else b"/* hit */")

    do_GET = _hit
    do_POST = _hit

    def log_message(self, *args):
        pass


if __name__ == "__main__":
    open(LOG, "w").close()
    http.server.HTTPServer(("127.0.0.1", 8765), Handler).serve_forever()
