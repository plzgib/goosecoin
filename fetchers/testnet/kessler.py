"""A stand-in for Kessler@Home's public statistics (PROTOCOL.md §5).

Serves /stats/tables.xml and /stats/user.gz with Last-Modified headers in virtual time. The two files
are set separately by the harness, so that a half-written export (new tables.xml, old user.gz) can be
shown. user.gz is compressed afresh on every request with a different gzip header time, as two real
downloads of the same file can differ in their compressed bytes.

    python3 fetchers/testnet/kessler.py CONF.json
"""
import gzip, io, json, random, re, sys, threading
from email.utils import formatdate

from common import Clock, JsonHandler, serve

TEMPLATE = open(__file__.rsplit("/", 1)[0] + "/data/tables-template.xml").read()

STATE = {"tables": None, "tables_lm": 0, "user": None, "user_lm": 0, "down": False, "requests": 0}
LOCK = threading.Lock()


def tables_xml(update_time):
    return re.sub(r"<update_time>\d+</update_time>", "<update_time>%d</update_time>" % update_time, TEMPLATE)


def user_xml(users):
    """users: list of dicts with id, name, total_credit (text), teamid (int or None); or 'raw' (the
    whole <user> element text) for edge cases."""
    out = ['<?xml version="1.0" encoding="utf-8"?>\n<users>\n']
    for u in users:
        if "raw" in u:
            out.append(u["raw"] + "\n")
            continue
        out.append("<user>\n <id>%s</id>\n <name>%s</name>\n <create_time>1793490564</create_time>\n"
                   " <total_credit>%s</total_credit>\n <expavg_credit>1.000000</expavg_credit>\n"
                   " <expavg_time>1795968602.425593</expavg_time>\n <cpid>%032x</cpid>\n"
                   % (u["id"], _esc(u["name"]), u["total_credit"], int(u["id"])))
        if u.get("teamid") is not None:
            out.append(" <teamid>%s</teamid>\n" % u["teamid"])
        out.append("</user>\n")
    out.append("</users>\n")
    return "".join(out)


def _esc(s):
    """A ">" stays as it is, as in a BOINC export: the characters ]]> can stand in a name."""
    return s.replace("&", "&amp;").replace("<", "&lt;")


class H(JsonHandler):
    def r_tables(self, rest, q):
        with LOCK:
            STATE["requests"] += 1
            if STATE["down"] or STATE["tables"] is None:
                return self._send(503, {"error": "down"})
            body, lm = STATE["tables"].encode(), STATE["tables_lm"]
        self._send(200, body, "text/xml", {"Last-Modified": formatdate(lm, usegmt=True)})

    def r_user(self, rest, q):
        with LOCK:
            if STATE["down"] or STATE["user"] is None:
                return self._send(503, {"error": "down"})
            raw, lm = STATE["user"], STATE["user_lm"]
        buf = io.BytesIO()
        with gzip.GzipFile(fileobj=buf, mode="wb", mtime=random.randrange(1 << 31)) as g:
            g.write(raw)
        self._send(200, buf.getvalue(), "application/x-gzip", {"Last-Modified": formatdate(lm, usegmt=True)})

    def c_publish(self, rest, q):
        """{"update_time": T, "tables_lm": t1}   and/or   {"users": [...] | "xml": "...", "user_lm": t2}"""
        obj = json.loads(self._body())
        with LOCK:
            if "update_time" in obj:
                STATE["tables"] = tables_xml(int(obj["update_time"]))
                STATE["tables_lm"] = int(obj.get("tables_lm", obj["update_time"]))
            if "users" in obj or "xml" in obj:
                STATE["user"] = (obj["xml"] if "xml" in obj else user_xml(obj["users"])).encode()
                STATE["user_lm"] = int(obj["user_lm"])
            if "down" in obj:
                STATE["down"] = bool(obj["down"])
        self._send(200, {"ok": True})


H.routes_get = {"/stats/tables.xml": H.r_tables, "/stats/user.gz": H.r_user}
H.routes_post = {"/ctl/publish": H.c_publish}


def main():
    conf = json.load(open(sys.argv[1]))
    host, port = conf["listen"].split(":")
    serve(H, host, int(port))
    print("kessler stand-in on", conf["listen"], flush=True)
    threading.Event().wait()


if __name__ == "__main__":
    main()
