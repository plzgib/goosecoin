"""python3 -m fetchers.b CONF.json"""
import json
import os
import sys
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(os.path.dirname(os.path.dirname(HERE)), "chain3"))

from fetchers import wire                 # noqa: E402
from fetchers.b.oracle import Oracle      # noqa: E402
from fetchers.b.store import sender_of    # noqa: E402
from fetchers.eventlog import say         # noqa: E402

ORACLE = None


class H(wire.DeadlineHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    _send = wire.DeadlineHandler.send_answer

    def do_GET(self):
        if self.path.split("?")[0] == "/status":
            return self._send(200, ORACLE.status())
        self._send(404, {"error": "no route"})

    def do_POST(self):
        path = self.path.split("?")[0]
        try:
            n = wire.content_length(self.headers.get("Content-Length"),
                                    wire.body_limit(path, self.header("X-Goose-From"), ORACLE.peers))
        except Exception:
            self.close_connection = True
            return self._send(413, {"error": "body missing its length or too large"})
        if not self.room_for(n):
            return self._send(503, wire.BUSY)
        raw = self.read_body(n)
        kinds = {"/oracle/proposal": "proposal", "/oracle/answer": "answer", "/oracle/signature": "signature",
                 "/oracle/snapshot": "snapshot", "/oracle/records": "records"}
        if path in kinds:
            # PROTOCOL.md 3a: the sender is the oracle whose key signed the message, never a bare header
            seat = ORACLE.seat
            try:
                frm, msg = wire.open_message(ORACLE.params, seat.keys, seat.pos, path, raw, self.header)
            except Exception:
                return self._send(400, {"error": "not JSON"})
            if frm not in seat.peers:
                return self._send(403, {"error": "not signed by an oracle of the list"})
            ORACLE.post_in(kinds[path], msg, seat.keys[frm])
            return self._send(200, {"queued": True})
        try:
            msg = json.loads(raw or b"{}")
        except Exception:
            return self._send(400, {"error": "not JSON"})
        if path == "/submit":
            sender = sender_of(wire.client_address(ORACLE.conf, self.header, self.client_address[0]))
            try:
                kind, hx = msg["type"], msg["hex"]
                data = bytes.fromhex(hx)
            except Exception:
                return self._send(400, {"error": "bad body"})
            return self._send(200, ORACLE.store.submit(kind, data, sender, wait=3.0))
        self._send(404, {"error": "no route"})


def first_ended(threads):
    """Waits until one of the threads has ended; its name."""
    while True:
        for t in threads:
            if not t.is_alive():
                return t.name
        time.sleep(1)


def main():
    global ORACLE
    conf = json.load(open(sys.argv[1]))
    ORACLE = Oracle(conf)
    host, port = conf["listen"].rsplit(":", 1)
    srv = wire.BoundedThreadingHTTPServer((host, int(port)), H, max_per_address=wire.per_address_cap(conf),
                                          door=wire.Door(conf, ORACLE.head_peer))
    web = threading.Thread(target=srv.serve_forever, name="serve_forever", daemon=True)
    web.start()
    threads = [web] + ORACLE.start()
    say("fetcher b at position %s on %s" % (ORACLE.pos, conf["listen"]), sys.stdout)
    # without one of them it would still answer /status and do only part of its work: end, to be started again
    say("fetcher b: the thread %s has ended, so the program ends" % first_ended(threads), sys.stderr)
    os._exit(1)             # at once: a normal exit first sends every message that still waits for a peer


if __name__ == "__main__":
    main()
