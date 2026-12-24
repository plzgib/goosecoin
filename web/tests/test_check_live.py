#!/usr/bin/env python3
"""web/check_live.py against a page on this computer: it passes the built page, and fails when one byte of a file is
changed, a file is missing, sent on elsewhere, cut short or of the wrong type, or a header is missing or comes twice.
Also web/build.py --node: the page's own policy names that node. Python 3 only: python3 web/tests/test_check_live.py"""
import functools
import http.server
import json
import shutil
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

WEB = Path(__file__).resolve().parent.parent
HEADERS = {h["key"]: h["value"] for h in json.loads((WEB / "vercel.json").read_text())["headers"][0]["headers"]}


class Host(http.server.SimpleHTTPRequestHandler):
    drop = twice = moved = plain = cut = None

    def do_GET(self):
        if self.path != self.moved:
            return super().do_GET()
        self.send_response(302)
        self.send_header("Location", "/elsewhere.js")
        self.end_headers()

    def guess_type(self, path):
        return "text/plain" if self.plain and str(path).endswith(self.plain) else super().guess_type(path)

    def send_header(self, k, v):
        super().send_header(k, int(v) + 1 if self.cut and k == "Content-Length" else v)

    def end_headers(self):
        for k, v in HEADERS.items():
            for _ in range((k != self.drop) + (k == self.twice)):
                self.send_header(k, v)
        super().end_headers()

    def log_message(self, *a):
        pass


def main():
    tmp = Path(tempfile.mkdtemp())
    dist, live = tmp / "dist", tmp / "live"
    subprocess.run([sys.executable, WEB / "build.py", "--out", dist], check=True, stdout=subprocess.DEVNULL)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Host, directory=live))
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def check(what, want, change=lambda: None, address=f"http://127.0.0.1:{server.server_port}", **host):
        shutil.rmtree(live, ignore_errors=True)
        shutil.copytree(dist, live)
        change()
        for k in ("drop", "twice", "moved", "plain", "cut"):
            setattr(Host, k, host.get(k))
        r = subprocess.run([sys.executable, WEB / "check_live.py", address, dist], capture_output=True, text=True)
        if r.returncode != want or (want and what not in r.stdout + r.stderr) or "Traceback" in r.stderr:
            sys.exit(f"FAILED: {what}: exit {r.returncode}\n{r.stdout}{r.stderr}")
        print(f"ok: {what}")

    def one_byte():
        b = bytearray((live / "goose-web.js").read_bytes())
        b[len(b) // 2] ^= 1
        (live / "goose-web.js").write_bytes(b)

    check("the built page", 0)
    check("goose-web.js: not the built file", 1, one_byte)
    check("fonts/", 1, lambda: shutil.rmtree(live / "fonts"))
    check("app.js: sent on to", 1, lambda: shutil.copyfile(live / "app.js", live / "elsewhere.js"), moved="/app.js")
    check("app.css: its type is text/plain, not text/css", 1, plain=".css")
    check("/: its type is text/plain, not text/html", 1, plain=".html")
    check("IncompleteRead", 1, cut=True)
    check("the address starts with https://", 1, address="the.page.example")
    for k in HEADERS:
        check(f"{k} is None", 1, drop=k)
        check(f"{k} is [", 1, twice=k)
    # another node: the page's own policy is the host's with that node, and without the header-only rule
    subprocess.run([sys.executable, WEB / "build.py", "--node", "https://node.example", "--out", dist], check=True, stdout=subprocess.DEVNULL)
    page = (dist / "index.html").read_text("utf-8")
    if "connect-src https://node.example" not in page or "pool.plzgib.info" in page or "frame-ancestors" in page or (dist.parent / "dist.building").exists():
        sys.exit("FAILED: build.py --node")
    print("ok: build.py --node")
    shutil.rmtree(tmp)


if __name__ == "__main__":
    main()
