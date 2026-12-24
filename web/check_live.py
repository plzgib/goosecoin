#!/usr/bin/env python3
"""Checks what a web wallet's host sends to this computer, now, against the page this repository builds.

    python3 web/build.py && python3 web/check_live.py https://the.page.example/ [web/dist]

It fetches the address itself and every file in the build's SHA256SUMS: each must come from the address asked, be the
built file, byte for byte, with its own content type, and with every header of web/vercel.json, once. It prints each
difference and ends with 1 if there is one. It does not show what the host sends to others or at another time, and it
does not look for files or headers beyond those lists. Python 3 only.
"""
import hashlib
import http.client
import json
import sys
import urllib.parse
import urllib.request
from pathlib import Path

WEB = Path(__file__).resolve().parent
TYPES = {".html": ("text/html",), ".css": ("text/css",), ".js": ("text/javascript", "application/javascript")}


def main():
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    base = sys.argv[1].rstrip("/") + "/"
    if not base.startswith(("https://", "http://127.0.0.1:")):
        sys.exit(f"check_live.py: {sys.argv[1]!r}: the address starts with https://")
    dist = Path(sys.argv[2]) if len(sys.argv) > 2 else WEB / "dist"
    headers = {h["key"]: h["value"] for h in json.loads((WEB / "vercel.json").read_text())["headers"][0]["headers"]}
    files = dict(reversed(line.split("  ", 1)) for line in (dist / "SHA256SUMS").read_text().splitlines())
    bad = []
    for name, want in [("", files["index.html"]), *files.items()]:
        url = base + urllib.parse.quote(name)
        try:
            with urllib.request.urlopen(url, timeout=30) as r:
                body, got, came = r.read(), r.headers, r.url
        except (OSError, http.client.HTTPException) as e:   # no answer, an error page, or an answer cut short
            bad.append(f"{name or '/'}: {e!r}")
            continue
        if came != url:
            bad.append(f"{name or '/'}: sent on to {came}")
        if hashlib.sha256(body).hexdigest() != want:
            bad.append(f"{name or '/'}: not the built file")
        types = TYPES.get(Path(name or "index.html").suffix)
        if types and got.get_content_type() not in types:   # with nosniff a browser refuses a script or style of another type
            bad.append(f"{name or '/'}: its type is {got.get_content_type()}, not {types[0]}")
        bad += [f"{name or '/'}: {k} is {got.get_all(k)}, not {[v]}" for k, v in headers.items() if got.get_all(k) != [v]]
    print("\n".join(bad) or f"{base} is this build: {len(files)} files and {len(headers)} headers match")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
