#!/usr/bin/env python3
"""A stand-in for the Pentelic cloud API, for testing the app's sign-in round trip on this Mac
until api-staging.pentelic.ai is live. It implements the BUILD.md contract for the endpoints the
app calls at sign-in and checks PKCE for real.

    python3 scripts/mock-cloud.py 8787 &
    CLOUD_URL=http://127.0.0.1:8787 open "build/Penmail Dev.app"     # or the binary directly

Click "Continue with Pentelic account", then play the site's part: ask the mock for a one-time
code bound to the challenge in the sign-in URL and open the callback:

    curl -s 'http://127.0.0.1:8787/_mock/approve?state=<state>&code_challenge=<challenge>'
    → prints penmail-dev://auth/callback?code=…&state=… ; `open` it.

Every request is logged to stdout.
"""
import base64
import hashlib
import json
import secrets
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlparse

CODES = {}      # code -> challenge
REFRESH = {}    # refresh token -> device id
ACCESS = set()
SCHEME = "penmail-dev"


def s256(verifier: str) -> str:
    return base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()


def tokens(device):
    access, refresh = "at_" + secrets.token_urlsafe(16), "rt_" + secrets.token_urlsafe(24)
    ACCESS.add(access)
    REFRESH[refresh] = device
    return {"access_token": access, "refresh_token": refresh, "device_id": device, "expires_in": 900}


class H(BaseHTTPRequestHandler):
    def _send(self, status, body=None):
        data = json.dumps(body).encode() if body is not None else b""
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _body(self):
        n = int(self.headers.get("content-length") or 0)
        return json.loads(self.rfile.read(n) or b"{}")

    def _authed(self):
        auth = self.headers.get("authorization", "")
        return auth.startswith("Bearer ") and auth[7:] in ACCESS

    def do_GET(self):
        u = urlparse(self.path)
        q = {k: v[0] for k, v in parse_qs(u.query).items()}
        if u.path == "/v1/healthz":
            return self._send(200, {"ok": True})
        if u.path == "/_mock/approve":
            code = "c_" + secrets.token_urlsafe(12)
            CODES[code] = q["code_challenge"]
            data = f"{SCHEME}://auth/callback?code={code}&state={q['state']}\n".encode()
            self.send_response(200)
            self.send_header("content-length", str(len(data)))
            self.end_headers()
            return self.wfile.write(data)
        if u.path == "/v1/me":
            if not self._authed():
                return self._send(401, {"error": "unauthorized"})
            return self._send(200, {
                "user": {"id": "u_mock", "email": "alex@lakeside.example", "name": "Alex Rivera"},
                "plan": "free", "plan_limits": {"devices": 2, "mailboxes": 3, "provider_rules": 10},
                "founder": False, "devices_used": 1,
            })
        self._send(404, {"error": "not_found"})

    def do_POST(self):
        u = urlparse(self.path)
        b = self._body()
        if u.path == "/v1/auth/app/exchange":
            challenge = CODES.pop(b.get("code", ""), None)
            if challenge is None or s256(b.get("code_verifier", "")) != challenge:
                return self._send(400, {"error": "invalid_grant", "message": "code or verifier didn't match"})
            print("device:", json.dumps(b.get("device")), flush=True)
            return self._send(200, tokens("dev_" + secrets.token_hex(4)))
        if u.path == "/v1/auth/refresh":
            device = REFRESH.pop(b.get("refresh_token", ""), None)
            if device is None:
                return self._send(401, {"error": "invalid_refresh"})
            return self._send(200, tokens(device))
        if u.path == "/v1/limits/mailbox":
            return self._send(200, {"allowed": b.get("count", 0) <= 3, "limit": 3})
        if u.path in ("/v1/auth/logout", "/v1/activity/ping"):
            return self._send(204 if self._authed() else 401)
        self._send(404, {"error": "not_found"})

    def log_message(self, fmt, *args):
        print(self.command, self.path.split("?")[0], args[1] if len(args) > 1 else "", flush=True)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8787
    HTTPServer(("127.0.0.1", port), H).serve_forever()
