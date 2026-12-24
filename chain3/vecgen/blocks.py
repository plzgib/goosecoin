"""Block vectors: every reason code of 02 §9 and every clause of it, the order of the checks, the edges of the
rules, and random families. Offered blocks are vectors whose verdict is what goose3 says; a case that means a
code says which, and the generator stops if it is not so."""
import random
import struct

from . import nets as N
from .fmt import hx
from .scn import Scn, forge, reseal, unmined
from goose3 import codec, crypto
from goose3.chain import Wallet, make_body, make_snapshot
from goose3.codec import Body, Header, OracleSet, Send, Snapshot
from goose3.params import BURN, MAX, POOL, VAULT
from goose3.state import state_root

SEED = 20260202


def gen(w, ctx, nets):
    from . import cases_header, cases_tx, cases_sci, cases_edge, cases_order, cases_fam, cases_eco, cases_money, cases_holes, cases_offer
    from . import cases_main, cases_main_net
    for mod in (cases_header, cases_tx, cases_sci, cases_edge, cases_order, cases_fam, cases_eco, cases_money, cases_holes, cases_offer,
                cases_main, cases_main_net):
        mod.gen(w, ctx, nets)


def pad32(b):
    return b + bytes(32 - len(b))
