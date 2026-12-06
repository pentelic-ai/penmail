#!/usr/bin/env python3
"""Live staging sign-in for the dev flavour, without a browser: this script plays the website's
server half of the hand-off exactly as pentelic.ai does it, against the staging WorkOS
environment and api-staging.pentelic.ai. The app does its own half for real (PKCE, the
`penmail-dev://` callback through LaunchServices, the code exchange, the refresh token in the
Keychain).

    scripts/live-sign-in.py "<the sign-in URL Penmail Dev shows>" [--password]

1. Reads `state` and `code_challenge` from the URL the app opened.
2. Signs dev@pentelic.ai in with WorkOS: an email code (default; the code is read from the
   Resend receiving API, since dev@pentelic.ai receives through Resend) or the test password
   (`--password`, read from PENTELIC_DEV_PASSWORD).
3. Asks the cloud for the one-time app code bound to the challenge (`/v1/auth/web/app-code`,
   internal secret), the same call the site makes.
4. Opens `penmail-dev://auth/callback?code=…&state=…`.

Needs ~/.config/pentelic/staging.env (WORKOS_API_KEY, WORKOS_CLIENT_ID, CLOUD_INTERNAL_SECRET)
and ~/.config/pentelic/prod.env (RESEND_API_KEY). Prints no secrets.
"""
import json
import os
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

EMAIL = os.environ.get("PENTELIC_DEV_EMAIL", "dev@pentelic.ai")
API = os.environ.get("CLOUD_URL", "https://api-staging.pentelic.ai").rstrip("/")


def env(path):
    out = {}
    for line in open(os.path.expanduser(path)):
        line = line.strip()
        if line and not line.startswith("#") and "=" in line:
            k, v = line.split("=", 1)
            out[k.strip()] = v.strip().strip('"').strip("'")
    return out


def call(method, url, body=None, headers=None):
    data = json.dumps(body).encode() if body is not None else None
    h = {"content-type": "application/json", "user-agent": "penmail-live-sign-in", **(headers or {})}
    req = urllib.request.Request(url, data=data, headers=h, method=method)
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        try:
            return e.code, json.loads(e.read() or b"null")
        except ValueError:
            return e.code, None


def latest_code(resend_key, since):
    """The newest 6-digit code mailed to EMAIL after `since` (unix seconds)."""
    auth = {"authorization": "Bearer " + resend_key}
    for _ in range(30):
        _, page = call("GET", "https://api.resend.com/emails/receiving?limit=10", headers=auth)
        for e in (page or {}).get("data", []):
            when = time.mktime(time.strptime(e["created_at"][:19], "%Y-%m-%dT%H:%M:%S")) - time.timezone
            if EMAIL in e.get("to", []) and when >= since - 5:
                _, full = call("GET", "https://api.resend.com/emails/receiving/" + e["id"], headers=auth)
                m = re.search(r"\b(\d{6})\b", (full.get("text") or "") + " " + (full.get("html") or ""))
                if m:
                    return m.group(1)
        time.sleep(2)
    sys.exit("no code arrived")


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    q = urllib.parse.parse_qs(urllib.parse.urlparse(sys.argv[1]).query)
    state, challenge, client = q["state"][0], q["code_challenge"][0], q.get("client", ["penmail-dev"])[0]
    device = q.get("device", [None])[0]
    st = env("~/.config/pentelic/staging.env")
    wos = {"authorization": "Bearer " + st["WORKOS_API_KEY"]}
    base = {"client_id": st["WORKOS_CLIENT_ID"], "client_secret": st["WORKOS_API_KEY"]}

    if "--password" in sys.argv:
        s, auth = call("POST", "https://api.workos.com/user_management/authenticate",
                       {**base, "grant_type": "password", "email": EMAIL, "password": os.environ["PENTELIC_DEV_PASSWORD"]})
        print("workos password sign-in:", s)
    else:
        since = time.time()
        s, _ = call("POST", "https://api.workos.com/user_management/magic_auth", {"email": EMAIL}, wos)
        print("workos email code sent:", s)
        code = latest_code(env("~/.config/pentelic/prod.env")["RESEND_API_KEY"], since)
        print("email code read from Resend")
        s, auth = call("POST", "https://api.workos.com/user_management/authenticate",
                       {**base, "grant_type": "urn:workos:oauth:grant-type:magic-auth:code", "code": code, "email": EMAIL})
        print("workos email code sign-in:", s)
    if s != 200:
        sys.exit(f"WorkOS refused: {auth}")
    user = auth["user"]
    name = " ".join(x for x in (user.get("first_name"), user.get("last_name")) if x) or None
    body = {"workos_user_id": user["id"], "email": user["email"], "name": name, "code_challenge": challenge,
            "code_challenge_method": "S256"}
    if device:
        body["device_name"] = device
    s, r = call("POST", API + "/v1/auth/web/app-code", body, {"x-internal-secret": st["CLOUD_INTERNAL_SECRET"]})
    print("cloud app code:", s)
    if s != 200:
        sys.exit(f"cloud refused: {r}")
    cb = f"{client}://auth/callback?" + urllib.parse.urlencode({"code": r["code"], "state": state})
    subprocess.run(["open", cb], check=True)
    print("opened", f"{client}://auth/callback?code=…&state={state[:6]}…")


if __name__ == "__main__":
    main()
