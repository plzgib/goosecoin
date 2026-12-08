"""python3 -m fetchers.b CONF.json"""
import json
import os
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(HERE)), "chain3"))

from fetchers import wire                 # noqa: E402
from fetchers.b.oracle import Oracle      # noqa: E402
from fetchers.b.store import sender_of    # noqa: E402

ORACLE = None


class H(wire.DeadlineHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def _send(self, code, obj):
        body = json.dumps(obj).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        if self.path.split("?")[0] == "/status":
            return self._send(200, ORACLE.status())
        self._send(404, {"error": "no route"})

    def do_POST(self):
        path = self.path.split("?")[0]
        try:
            n = wire.content_length(self.headers.get("Content-Length"),
                                    wire.body_limit(path, self.headers.get("X-Goose-From"), ORACLE.peers))
        except Exception:
            self.close_connection = True
            return self._send(413, {"error": "body missing its length or too large"})
        raw = self.read_body(n)
        try:
            msg = json.loads(raw or b"{}")
        except Exception:
            return self._send(400, {"error": "not JSON"})
        if path == "/submit":
            sender = sender_of(wire.client_address(ORACLE.conf, self.headers.get, self.client_address[0]))
            try:
                kind, hx = msg["type"], msg["hex"]
                data = bytes.fromhex(hx)
            except Exception:
                return self._send(400, {"error": "bad body"})
            return self._send(200, ORACLE.store.submit(kind, data, sender, wait=3.0))
        kinds = {"/oracle/proposal": "proposal", "/oracle/answer": "answer", "/oracle/signature": "signature",
                 "/oracle/snapshot": "snapshot", "/oracle/records": "records"}
        if path in kinds:
            # PROTOCOL.md 3a: the sender is the oracle whose key signed the message, never a bare header
            try:
                _, keys = ORACLE.chain.oracles()
                frm = wire.verified_sender(ORACLE.params, keys, ORACLE.pos, path, msg,
                                           self.headers.get("X-Goose-From"), self.headers.get("X-Goose-Wire"))
            except Exception:
                frm = None
            if frm is None or frm not in ORACLE.peers:
                return self._send(403, {"error": "not signed by an oracle of the list"})
            ORACLE.post_in(kinds[path], msg, frm)
            return self._send(200, {"queued": True})
        self._send(404, {"error": "no route"})


def main():
    global ORACLE
    conf = json.load(open(sys.argv[1]))
    ORACLE = Oracle(conf)
    host, port = conf["listen"].rsplit(":", 1)
    srv = wire.BoundedThreadingHTTPServer((host, int(port)), H, max_per_address=wire.per_address_cap(conf))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    ORACLE.start()
    print("fetcher b at position %s on %s" % (conf["position"], conf["listen"]), flush=True)
    threading.Event().wait()


if __name__ == "__main__":
    main()
