"""Makes fetchers/golden/inputs/kessler-users.xml: the anonymised real Kessler user file of 2026-11-30 (548 users,
fetchers/testnet/data) with six test accounts added at the end. Run once; the file is then recorded and never
rewritten by a refactor."""
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "testnet"))
sys.path.insert(0, os.path.join(HERE, "..", ".."))
sys.path.insert(0, os.path.join(HERE, "..", "..", "chain3"))
from goose3.chain import Wallet  # noqa: E402
from kessler import user_xml  # noqa: E402

from fetchers.golden import replay as R  # noqa: E402
from fetchers.a import core as C  # noqa: E402

base = open(os.path.join(HERE, "..", "testnet", "data", "users-2026-11-30.xml"), encoding="utf-8").read()
rows = re.findall(r"<user>.*?</user>", base, re.S)
users = []
for uid, w, team in zip(R.TEST_USERS, R.TEST_WALLETS, R.TEST_TEAMS):
    addr = Wallet.from_int(w).addr
    name = "name%d [%s]" % (uid, C.code_of(addr)) if uid != R.TEST_USERS[-1] else "no code here"
    users.append({"id": uid, "name": name, "total_credit": "%d.%03d9" % (1000 * (uid - 690), uid - 690), "teamid": team})
users.append({"id": R.BYSTANDER, "name": "bystander", "total_credit": "5.5", "teamid": 79})
head = '<?xml version="1.0" encoding="utf-8"?>\n<users>\n'
out = head + "".join(r + "\n" for r in rows) + user_xml(users)[len(head):]
os.makedirs(os.path.join(HERE, "inputs"), exist_ok=True)
open(os.path.join(HERE, "inputs", "kessler-users.xml"), "w", encoding="utf-8", newline="\n").write(out)
print("wrote", len(rows), "recorded users and", len(users), "test users")
