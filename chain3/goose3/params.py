"""06: every parameter per network, the derived values, the constraint checks, PARAMS_HASH, the
first block and CHAIN_ID. Parameters are data: `Params.replace(...)` makes a variant (for tests,
with shortened values) and re-runs the constraints of 06 §1."""
import dataclasses
import functools
import struct

from .errors import ParamError
from .hashing import H, KINDS, address_of, prefix as _prefix

MAX = (1 << 256) - 1

# 01 §3 reserved addresses.
BURN = bytes(32)
POOL = bytes(31) + b"\x01"
VAULT = bytes(31) + b"\x02"
ZERO31 = bytes(31)


def is_reserved(addr):
    """Every address whose first 31 bytes are zero is reserved (01 §3)."""
    return addr[:31] == ZERO31


# The 27 numbers hashed into PARAMS_HASH, in the order of 06 §3.
HASHED_U64 = (
    "COIN", "MAX_SUPPLY", "EMISSION_K", "BLOCK_TIME", "RETARGET_WINDOW", "DAY_BLOCKS", "WINDOW_DAYS",
    "MIN_ACCOUNTS", "CAP_MILLI_PER_SEC", "FLOOR_MILLI",
    "HOLD_BLOCKS", "VAULT_DRIP_BLOCKS", "MIN_FEE", "MAX_TXS",
    "MAX_SPLIT", "MAX_NEW_MEMBERS", "MAX_BODY_BYTES",
    "MAX_WEIGHT", "EPOCH_BLOCKS", "SCI_TEAM", "MAX_SNAP_ENTRIES",
    "MAX_SNAP_CONFIRMS", "MAX_ORACLES", "ORACLE_DELAY_BLOCKS", "REBIND_BLOCKS", "SNAP_AGE_BLOCKS",
    "SPREAD_DAYS",
)

POW_RANDOMX, POW_TEST = 1, 2

# 01 §5 and 06 §1: the header layout of a network, fixed from its first block. Format 1 is the 194-byte
# header; format 2 is the 190-byte layout that stock XMRig mines (a 4-byte nonce at byte 39) with the
# Monero-style work check of 04 §1 (g, 2026-12-07). Only goosecoin-3-xmrig and test variants use format 2.
HEADER_CLASSIC, HEADER_XMRIG = 1, 2

# 06 §1 policy constants that a constraint refers to. Not chain rules and not hashed.
REORG_LIMIT = 2_880                 # one day of 30-second blocks (g, 2026-12-02: doubled with the block time)

# 06 §1 and 08 §3.3: every oracle set, the launch set and each one the admin key names later, is exactly
# ORACLE_COUNT keys of which ORACLE_SET_K must sign a snapshot. Fixed in the rules: the admin key chooses the
# three keys, never how many there are or how many must sign.
ORACLE_SET_K = 2
ORACLE_COUNT = 3

# The public wallet secret of 06 §1: 31 zero bytes, then 0x01. Its key is the test admin key on
# goosecoin-3-test and goosecoin-3-rehearsal, and is refused on goosecoin-3.
TEST_SECRET = bytes(31) + b"\x01"
# The three public oracle secrets of 06 §1: 31 zero bytes, then 0x02, 0x03 and 0x04.
ORACLE_SECRETS = tuple(bytes(31) + bytes([i]) for i in (2, 3, 4))
# The public dev wallet secret of 06 §1: 24 zero bytes, then the ASCII bytes "goosedev" (not a small number, so
# that no test wallet made from a counter has it). The address of its key is DEV_ADDR on goosecoin-3-test and
# goosecoin-3-rehearsal, and is refused on goosecoin-3.
DEV_SECRET = bytes(24) + b"goosedev"

NETWORKS = ("goosecoin-3", "goosecoin-3-test", "goosecoin-3-rehearsal", "goosecoin-3-xmrig",
            "goosecoin-main", "goosecoin-main-rehearsal")

# 06 §1: the main chain and its rehearsal network. They differ from goosecoin-3 in four values only: a
# payout day of 2,880 blocks (one day, g 2026-12-05), a 7-day credit window (g 2026-12-05, ISSUES O2),
# at least 3 science accounts for a payout (g 2026-12-07, lowered from 25) and no dev share (g 2026-12-08).
MAIN_NET = "goosecoin-main"
MAIN_REHEARSAL_NET = "goosecoin-main-rehearsal"
MAIN_NETWORKS = (MAIN_NET, MAIN_REHEARSAL_NET)
MAIN_VALUES = dict(DAY_BLOCKS=2_880, WINDOW_DAYS=7, MIN_ACCOUNTS=3, DEV_SHARE=0, ASERT_HALF_LIFE=3_600)
# goosecoin-main-rehearsal's built-in GENESIS_TIME; a rehearsal may start with its own (--genesis-time)
MAIN_REHEARSAL_GENESIS_TIME = 1_800_000_000
# 06 §1 (g, 2026-12-08: "short rehearsal, launch tonight"): goosecoin-main-rehearsal only has a short payout day and
# vault, goosecoin-main's ratios at 1/12 the length: a 2-hour payout day, a 1-hour hold and 2 hours of drip. So one
# rehearsal sees a payout day and a vault tranche hold and drip in about 3 hours. goosecoin-main keeps its values.
MAIN_REHEARSAL_SHORT = dict(DAY_BLOCKS=240, HOLD_BLOCKS=120, VAULT_DRIP_BLOCKS=240)


@functools.lru_cache(maxsize=None)
def public_test_keys():
    """(pk, sk, address) of the public test key. Needs the native library."""
    from . import crypto
    pk, sk = crypto.wallet_keys(TEST_SECRET)
    return pk, sk, address_of(pk)


@functools.lru_cache(maxsize=None)
def public_dev_address():
    """The address of the public dev wallet secret (06 §1). Needs the native library."""
    from . import crypto
    return address_of(crypto.wallet_keys(DEV_SECRET)[0])


@functools.lru_cache(maxsize=None)
def public_oracle_keys():
    """[(pk, sk)] of the three public oracle secrets, in ascending byte order of the public keys
    (06 §1). Needs the native library."""
    from . import crypto
    return tuple(sorted(crypto.wallet_keys(s) for s in ORACLE_SECRETS))


@functools.lru_cache(maxsize=None)
def public_test_keys_and_addresses():
    """(public keys, addresses) of the five public test keys of 06 §1: the test admin key, the dev
    key and the three oracle keys. goosecoin-3 refuses every one of them in every role. Needs the
    native library."""
    from . import crypto
    pks = (public_test_keys()[0], crypto.wallet_keys(DEV_SECRET)[0]) + tuple(k for k, _ in public_oracle_keys())
    return pks, tuple(address_of(k) for k in pks)


@dataclasses.dataclass(frozen=True)
class Params:
    NET_ID: str
    COIN: int
    MAX_SUPPLY: int
    EMISSION_K: int
    BLOCK_TIME: int
    RETARGET_WINDOW: int
    DAY_BLOCKS: int
    WINDOW_DAYS: int
    MIN_ACCOUNTS: int
    CAP_MILLI_PER_SEC: int
    FLOOR_MILLI: int
    HOLD_BLOCKS: int
    VAULT_DRIP_BLOCKS: int
    MIN_FEE: int
    MAX_TXS: int
    MAX_SPLIT: int
    MAX_NEW_MEMBERS: int
    MAX_BODY_BYTES: int
    MAX_WEIGHT: int
    EPOCH_BLOCKS: int
    SCI_TEAM: int
    MAX_SNAP_ENTRIES: int
    MAX_SNAP_CONFIRMS: int
    MAX_ORACLES: int
    ORACLE_DELAY_BLOCKS: int
    REBIND_BLOCKS: int
    SNAP_AGE_BLOCKS: int
    SPREAD_DAYS: int
    POW_ALGO: int
    START_TARGET: int
    POW_LIMIT: int
    VERSION_SCHEDULE: tuple
    ADMIN_PK: bytes
    DEV_ADDR: bytes          # g, 2026-12-02: the dev wallet; 1% of each block reward and 30% of each fee (DEV_SHARE 1)
    GENESIS_TIME: int
    GENESIS_HEIGHT: int
    ORACLE_K: int
    ORACLE_KEYS: tuple
    # 01 §5, 06 §1: 1 (194-byte header) or 2 (190-byte XMRig layout, little-endian work check). Hashed into
    # PARAMS_HASH only when it is not 1 (06 §3), so that no format-1 network changes.
    HEADER_FORMAT: int = HEADER_CLASSIC
    # 03 §3.1, §4.1, 06 §1: 1, the dev wallet takes 1% of each block reward and 30% of each fee (every goosecoin-3
    # network); 0, there is no dev share (goosecoin-main, g 2026-12-08): the reward is split 20% miners, 30% goose
    # pool, the rest to the science vault, and a fee 70% goose pool, 30% burned. Hashed only when it is 0 (06 §3).
    DEV_SHARE: int = 1
    # 06 §1, §3: 32 bytes nobody knew before launch day, chosen by g at launch (the hash of a named Bitcoin block,
    # issue 28: no blocks mined before the launch). All zero means none: every goosecoin-3 network and the main
    # rehearsal network. goosecoin-main needs one. Hashed into PARAMS_HASH only when it is not all zero (06 §3), so
    # no other network's hash changes; through PARAMS_HASH it is in the first block, so in CHAIN_ID and every block.
    LAUNCH_SEED: bytes = bytes(32)
    # 04 §2, 06 §1 (issue 29, g 2026-12-08): 0, the 60-block average rule for every block (every goosecoin-3
    # network); otherwise the half-life in seconds of the ASERT rule that takes over after block ASERT_ANCHOR
    # (goosecoin-main and its rehearsal: 3,600). Hashed only when it is not 0 (06 §3), so no other network's hash changes.
    ASERT_HALF_LIFE: int = 0
    # 01 §9: the one-time change to the state that a version may define, as pairs (version, f) with
    # f a function from a State to a State. It is carried here, is not hashed (like VERSION_SCHEDULE,
    # 06 §3) and is empty on every goosecoin-3 network. Tests give a second version one.
    STATE_CHANGES: tuple = ()
    # 05 §5: a first state given to a test or rehearsal network (from a state file, 05 §6), as the
    # State itself. None means the empty first state, with only the launch oracle set: always so on
    # goosecoin-3, which starts with fresh balances (file 09). It is not hashed.
    FIRST_STATE: object = dataclasses.field(default=None, compare=False, repr=False)

    def __post_init__(self):
        check_constraints(self)

    def replace(self, **kw):
        """A variant with some values changed. The constraints run again."""
        return dataclasses.replace(self, **kw)

    # ---- derived values (06 §1) ----
    @property
    def WINDOW_BLOCKS(self):
        return self.DAY_BLOCKS * self.WINDOW_DAYS

    @property
    def CAP_MILLI(self):
        return self.CAP_MILLI_PER_SEC * self.BLOCK_TIME * self.WINDOW_BLOCKS

    @functools.cached_property
    def CTX_TX(self):
        return self.NET_ID.encode("ascii") + b"/tx"

    @functools.cached_property
    def CTX_ADMIN(self):
        return self.NET_ID.encode("ascii") + b"/admin"

    @functools.cached_property
    def CTX_SNAP(self):
        return self.NET_ID.encode("ascii") + b"/snap"

    @functools.cached_property
    def CTX_BIND(self):
        return self.NET_ID.encode("ascii") + b"/bind"

    @functools.cached_property
    def CTX_AGREE(self):
        return self.NET_ID.encode("ascii") + b"/agree"

    @functools.cached_property
    def CTX_KEEP(self):
        return self.NET_ID.encode("ascii") + b"/keep"

    def version_at(self, h):
        """01 §9: the version of the last pair whose height is <= h."""
        v = None
        for height, version in self.VERSION_SCHEDULE:
            if height <= h:
                v = version
            else:
                break
        return v

    def state_change_at(self, h):
        """The function of 01 §9 to apply before the block at height h, or None. It is the change of
        the version that block starts: the block's height is the activation height of a schedule
        entry (not the first block, which no rule checks)."""
        if h <= self.GENESIS_HEIGHT:
            return None
        v = self.version_at(h)
        if v == self.version_at(h - 1):
            return None
        for ver, f in self.STATE_CHANGES:
            if ver == v:
                return f
        return None

    # ---- hashing with this network's tags ----
    def prefix(self, kind):
        return _tag_prefix(self.NET_ID, kind)

    def H(self, kind, data):
        return H(self.NET_ID, kind, data)

    # ---- 06 §3 ----
    @functools.cached_property
    def PARAMS_HASH(self):
        data = b"".join(struct.pack("<Q", getattr(self, n)) for n in HASHED_U64)
        data += bytes([self.POW_ALGO])
        data += self.START_TARGET.to_bytes(32, "big")
        data += self.POW_LIMIT.to_bytes(32, "big")
        data += H(self.NET_ID, "admin-key", self.ADMIN_PK)
        data += self.DEV_ADDR
        if self.HEADER_FORMAT != HEADER_CLASSIC:
            data += bytes([self.HEADER_FORMAT])
        if self.DEV_SHARE != 1:
            data += bytes([self.DEV_SHARE])
        if self.LAUNCH_SEED != bytes(32):
            data += self.LAUNCH_SEED
        if self.ASERT_HALF_LIFE != 0:
            data += b"asert" + struct.pack("<Q", self.ASERT_HALF_LIFE)
        return H(self.NET_ID, "params", data)

    @property
    def asert_anchor_height(self):
        """04 §2: the height of the ASERT anchor block, or None on a network with the average rule only."""
        return self.GENESIS_HEIGHT + self.ASERT_ANCHOR if self.ASERT_HALF_LIFE else None

    @property
    def ASERT_ANCHOR(self):
        """04 §2: the block, counted from the first block, after which ASERT sets the target: 2 + 4 * RETARGET_WINDOW
        (242: about two hours of the average rule first, so a launch-day rush is met at the average rule's speed)."""
        return 2 + 4 * self.RETARGET_WINDOW

    # ---- 06 §2 ----
    def genesis_state(self):
        """GENESIS_STATE (05 §5): the first state given, or the empty state of goosecoin-3-test with
        the launch oracle set."""
        from .state import SciState, State
        # 05 §5 and 06 §1: a test variant may start from a state file; it is passed in as Params.FIRST_STATE.
        if self.FIRST_STATE is not None:
            # 05 §5 and 05 §1: a state that was not made by apply_block is checked when it is given.
            from . import invariants
            invariants.check_state(self, self.FIRST_STATE, self.GENESIS_HEIGHT)
            from .statefile import check_first_state
            check_first_state(self, self.FIRST_STATE)
            return self.FIRST_STATE
        return State.from_accounts({}, 0, 0, SciState.initial(self.ORACLE_K, self.ORACLE_KEYS))

    @functools.cached_property
    def genesis_state_root(self):
        """05 §5: the root of GENESIS_STATE. For the empty state it is
        H("state", u64(0) || u64(0) || ext_root || u64(0))."""
        from .state import state_root_naive
        return state_root_naive(self, self.genesis_state())

    @property
    def HEADER_LEN(self):
        """01 §5: 194 bytes in format 1, 190 in format 2."""
        return 190 if self.HEADER_FORMAT == HEADER_XMRIG else 194

    @functools.cached_property
    def genesis_header(self):
        """The header bytes of the first block (194 in format 1, 190 in format 2)."""
        from .codec import Header
        return Header(1, self.GENESIS_HEIGHT, bytes(32), self.GENESIS_TIME, self.START_TARGET.to_bytes(32, "big"), BURN,
                      self.PARAMS_HASH, self.genesis_state_root, 0, 0, fmt=self.HEADER_FORMAT).encode()

    @functools.cached_property
    def CHAIN_ID(self):
        """CHAIN_ID = block_id of the first block = H("block", its header bytes)."""
        return H(self.NET_ID, "block", self.genesis_header)


@functools.lru_cache(maxsize=None)
def _tag_prefix(net_id, kind):
    return _prefix(net_id, kind)


def check_constraints(p):
    """06 §1 'Constraints', item for item and in the order written there. A node MUST refuse to start
    with parameters that break any of them. Python integers do not overflow, so the derived values
    are worked out exactly and a check cannot itself overflow."""
    def need(cond, msg):
        if not cond:
            raise ParamError(msg)

    def fits(v, bits):
        return isinstance(v, int) and not isinstance(v, bool) and 0 <= v < (1 << bits)

    # Every number in the table except the two targets fits in 64 bits.
    for name in HASHED_U64 + ("POW_ALGO", "GENESIS_TIME", "GENESIS_HEIGHT"):
        need(fits(getattr(p, name), 64), f"{name} must fit in 64 bits")
    need(all(fits(h, 64) for h, _ in p.VERSION_SCHEDULE), "every height in VERSION_SCHEDULE must fit in 64 bits")
    # These are at least 1.
    for name in ("HOLD_BLOCKS", "DAY_BLOCKS", "WINDOW_DAYS", "VAULT_DRIP_BLOCKS",
                 "EMISSION_K", "RETARGET_WINDOW", "EPOCH_BLOCKS", "MIN_ACCOUNTS", "FLOOR_MILLI",
                 "BLOCK_TIME", "COIN", "MAX_SUPPLY", "SCI_TEAM", "ORACLE_DELAY_BLOCKS",
                 "REBIND_BLOCKS", "SNAP_AGE_BLOCKS"):
        need(getattr(p, name) >= 1, f"{name} must be at least 1")
    need(1 <= p.SPREAD_DAYS <= 254, "SPREAD_DAYS must be between 1 and 254")
    # Upper bounds, so that every width stated in 01 §1 holds.
    need(p.MAX_SUPPLY <= 1 << 56, "MAX_SUPPLY must be at most 2^56")
    need(p.DAY_BLOCKS <= 1 << 20, "DAY_BLOCKS must be at most 2^20")
    for name in ("HOLD_BLOCKS", "WINDOW_DAYS", "VAULT_DRIP_BLOCKS", "RETARGET_WINDOW",
                 "EPOCH_BLOCKS", "MIN_ACCOUNTS", "BLOCK_TIME", "CAP_MILLI_PER_SEC",
                 "SCI_TEAM", "ORACLE_DELAY_BLOCKS", "REBIND_BLOCKS", "SNAP_AGE_BLOCKS", "GENESIS_HEIGHT"):
        need(getattr(p, name) < 1 << 32, f"{name} must fit in 32 bits")
    need(p.WINDOW_BLOCKS < 1 << 32, "WINDOW_BLOCKS must fit in 32 bits")
    need(p.CAP_MILLI <= (1 << 63) - 1, "CAP_MILLI must be at most 2^63 - 1")
    need(1 <= p.START_TARGET <= p.POW_LIMIT <= MAX, "need 1 <= START_TARGET <= POW_LIMIT <= MAX")
    need(p.FLOOR_MILLI <= p.CAP_MILLI, "FLOOR_MILLI must be at most CAP_MILLI")
    need(p.MAX_NEW_MEMBERS <= p.MAX_SPLIT, "MAX_NEW_MEMBERS must be at most MAX_SPLIT")
    for name in ("MAX_SPLIT", "MAX_TXS", "MAX_WEIGHT", "MAX_SNAP_ENTRIES", "MAX_SNAP_CONFIRMS"):
        need(getattr(p, name) < 1 << 32, f"{name} must fit in 32 bits")
    need(ORACLE_COUNT <= p.MAX_ORACLES <= 8, "MAX_ORACLES must be between 3 and 8")
    keys = p.ORACLE_KEYS
    need(len(keys) == ORACLE_COUNT and all(isinstance(k, bytes) and len(k) == 1312 for k in keys),
         "ORACLE_KEYS must hold exactly 3 keys of 1,312 bytes")
    need(all(a < b for a, b in zip(keys, keys[1:])), "ORACLE_KEYS must be in strictly ascending byte order")
    need(p.ORACLE_K == ORACLE_SET_K, "ORACLE_K must be 2")
    need(p.POW_ALGO in (POW_RANDOMX, POW_TEST), "POW_ALGO must be 1 or 2")
    need(len(p.NET_ID) >= 1 and all(0x21 <= ord(c) <= 0x7E for c in p.NET_ID),
         "NET_ID must not be empty and every byte must be between 0x21 and 0x7E")
    need(all(len(p.NET_ID) + 1 + len(k) < 256 for k in KINDS), "every hash tag must be shorter than 256 bytes")
    need(len(p.ADMIN_PK) == 1312, "ADMIN_PK must be 1,312 bytes")
    need(isinstance(p.DEV_ADDR, bytes) and len(p.DEV_ADDR) == 32 and not is_reserved(p.DEV_ADDR),
         "DEV_ADDR must be 32 bytes and not a reserved address")
    vs = p.VERSION_SCHEDULE
    need(len(vs) >= 1 and vs[0][0] == p.GENESIS_HEIGHT, "VERSION_SCHEDULE must start at GENESIS_HEIGHT")
    for (h0, v0), (h1, v1) in zip(vs, vs[1:]):
        need(h1 > h0 and v1 > v0, "VERSION_SCHEDULE must be strictly ascending in both")
    need(all(fits(v, 16) for _, v in vs), "every version in VERSION_SCHEDULE must fit in 16 bits")
    need(REORG_LIMIT < p.EPOCH_BLOCKS, "REORG_LIMIT must be less than EPOCH_BLOCKS (07 §5)")
    # 06 §1: HEADER_FORMAT is 1 or 2; goosecoin-3 and goosecoin-3-rehearsal keep format 1 and goosecoin-3-xmrig
    # is format 2; a variant of goosecoin-3-test may have either.
    need(p.HEADER_FORMAT in (HEADER_CLASSIC, HEADER_XMRIG) and not isinstance(p.HEADER_FORMAT, bool),
         "HEADER_FORMAT must be 1 or 2")
    if p.NET_ID in ("goosecoin-3", "goosecoin-3-rehearsal") + MAIN_NETWORKS:
        need(p.HEADER_FORMAT == HEADER_CLASSIC, f"{p.NET_ID} has HEADER_FORMAT 1")
    if p.NET_ID == "goosecoin-3-xmrig":
        need(p.HEADER_FORMAT == HEADER_XMRIG, "goosecoin-3-xmrig has HEADER_FORMAT 2")
    # 06 §1: DEV_SHARE is 1 or 0; the goosecoin-3 networks keep the dev share, the main networks have none, a
    # variant of goosecoin-3-test may have either
    need(p.DEV_SHARE in (0, 1) and not isinstance(p.DEV_SHARE, bool), "DEV_SHARE must be 0 or 1")
    if p.NET_ID in ("goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig"):
        need(p.DEV_SHARE == 1, f"{p.NET_ID} has DEV_SHARE 1")
    if p.NET_ID in MAIN_NETWORKS:
        need(p.DEV_SHARE == 0, f"{p.NET_ID} has DEV_SHARE 0 (no dev share)")
    # 06 §1: LAUNCH_SEED is 32 bytes; all zero (none) on every goosecoin-3 network and on goosecoin-main-rehearsal
    need(isinstance(p.LAUNCH_SEED, bytes) and len(p.LAUNCH_SEED) == 32, "LAUNCH_SEED must be 32 bytes")
    if p.NET_ID in ("goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig", MAIN_REHEARSAL_NET):
        need(p.LAUNCH_SEED == bytes(32), f"{p.NET_ID} has no LAUNCH_SEED")
    # 04 §2, 06 §1 (issue 29): ASERT_HALF_LIFE is 0 (the average rule) or a whole number of seconds from BLOCK_TIME
    # to 2^32; 0 on every goosecoin-3 network, 3,600 on the main networks
    need(isinstance(p.ASERT_HALF_LIFE, int) and not isinstance(p.ASERT_HALF_LIFE, bool)
         and (p.ASERT_HALF_LIFE == 0 or p.BLOCK_TIME <= p.ASERT_HALF_LIFE <= 2**32),
         "ASERT_HALF_LIFE must be 0 or from BLOCK_TIME to 2^32")
    if p.NET_ID in ("goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig"):
        need(p.ASERT_HALF_LIFE == 0, f"{p.NET_ID} has ASERT_HALF_LIFE 0")
    if p.NET_ID in MAIN_NETWORKS:
        need(p.ASERT_HALF_LIFE == MAIN_VALUES["ASERT_HALF_LIFE"], f"{p.NET_ID} has ASERT_HALF_LIFE 3,600")
    if p.NET_ID == "goosecoin-3":
        # 06 §1 (the networks): a node refuses the public test keys on goosecoin-3, no option to override:
        # none of the five public keys or their addresses may appear in any role.
        pks, addrs = public_test_keys_and_addresses()
        need(p.ADMIN_PK not in pks and p.DEV_ADDR not in addrs and not any(k in pks for k in p.ORACLE_KEYS),
             "goosecoin-3 must not use a public test key")
        # 05 §5, 06 §1: goosecoin-3 starts with fresh balances, from the empty first state at height 0
        # (g, 2026-12-02). Checked here as well, so that no keyword, override or replace() gets past it.
        need(p.GENESIS_HEIGHT == 0 and p.FIRST_STATE is None,
             "goosecoin-3 starts from the empty first state at height 0 (05 §5)")
        # 06 §1: GENESIS_TIME is set at launch; 0 is refused (the Rust rules build goosecoin-3 with 0 until then)
        need(p.GENESIS_TIME != 0, "goosecoin-3 needs GENESIS_TIME (set at launch)")
    if p.NET_ID == MAIN_NET:
        # 06 §1: goosecoin-main refuses the public test keys and goosecoin-3's launch keys, with no option to
        # override: none of them or their addresses may appear in any role.
        pks, addrs = public_test_keys_and_addresses()
        need(p.ADMIN_PK not in pks and p.DEV_ADDR not in addrs and not any(k in pks for k in p.ORACLE_KEYS),
             "goosecoin-main must not use a public test key")
        pks, addrs = goosecoin_3_launch_keys_and_addresses()
        need(p.ADMIN_PK not in pks and p.DEV_ADDR not in addrs and not any(k in pks for k in p.ORACLE_KEYS),
             "goosecoin-main must not use a launch key of goosecoin-3")
        # 05 §5, 09: fresh balances, from the empty first state at height 0
        need(p.GENESIS_HEIGHT == 0 and p.FIRST_STATE is None,
             "goosecoin-main starts from the empty first state at height 0 (05 §5)")
        # 06 §1: its four values (MAIN_VALUES) are fixed in the rules
        need(all(getattr(p, k) == v for k, v in MAIN_VALUES.items()),
             "goosecoin-main has DAY_BLOCKS 2,880, WINDOW_DAYS 7, MIN_ACCOUNTS 3 and DEV_SHARE 0")
        need(p.GENESIS_TIME != 0, "goosecoin-main needs GENESIS_TIME (set at launch)")
        # 06 §1 (issue 28): a value nobody knew before launch day is in the first block, so no block can be mined early
        need(p.LAUNCH_SEED != bytes(32), "goosecoin-main needs LAUNCH_SEED (set at launch)")


# goosecoin-3's GENESIS_TIME (06 §1, set at launch); None until the launch pin (node/tools/pin_launch.py)
LAUNCH_GENESIS_TIME = 1796376600

# goosecoin-3-xmrig's GENESIS_TIME (06 §1), built in like the rehearsal's: 2026-12-07 00:00:00 UTC
XMRIG_GENESIS_TIME = 1_796_601_600

# goosecoin-main's GENESIS_TIME (06 §1, set at launch); None until the launch pin
# (node/tools/pin_launch.py --net goosecoin-main)
MAIN_GENESIS_TIME = 1796864400

# goosecoin-main's LAUNCH_SEED (06 §1, set at launch: the hash of a named Bitcoin block, as hex the way block
# explorers show it); None until the launch pin (node/tools/pin_launch.py --net goosecoin-main --launch-seed)
MAIN_LAUNCH_SEED = "0000000000000000000081ac7ea68ccb121deb5c39e1c4e0f96d815859205fa6"

def _spec_path(name):
    import os
    return os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))), "spec", name)


def _read_launch_keys(name):
    import json
    with open(_spec_path(name), encoding="utf-8") as f:
        d = json.load(f)
    return (bytes.fromhex(d["admin_pk"]), bytes.fromhex(d["dev_addr_hex"]),
            tuple(bytes.fromhex(k) for k in d["oracle_keys"]))


def launch_keys():
    """goosecoin-3's launch keys (06 §1, set at launch) from spec/launch-keys.json, public keys only:
    (ADMIN_PK, DEV_ADDR, ORACLE_KEYS). The Rust rules hold the same values (node/tools/launch_keys.py)."""
    return _read_launch_keys("launch-keys.json")


def main_launch_keys():
    """goosecoin-main's launch keys (06 §1) from spec/launch-keys-mainnet.json, public keys only:
    (ADMIN_PK, DEV_ADDR, ORACLE_KEYS). The Rust rules hold the same values (node/tools/launch_keys.py)."""
    return _read_launch_keys("launch-keys-mainnet.json")


@functools.lru_cache(maxsize=None)
def goosecoin_3_launch_keys_and_addresses():
    """(public keys, addresses) of goosecoin-3's launch keys: its admin key and three oracle keys, their
    addresses and its dev wallet. goosecoin-main refuses every one of them in every role."""
    admin, dev, oracles = launch_keys()
    pks = (admin,) + tuple(oracles)
    return pks, tuple(address_of(k) for k in pks) + (dev,)


_COMMON = dict(
    # g, 2026-12-02: 10,000,000 GOOSE and 30-second blocks. EMISSION_K stays 4,549,684, so the half-life is
    # 3 years (g's pick); every other rule counted in blocks is doubled so that its real time stays the same
    COIN=100_000_000, MAX_SUPPLY=1_000_000_000_000_000, EMISSION_K=4_549_684, BLOCK_TIME=30,
    RETARGET_WINDOW=60, DAY_BLOCKS=120, WINDOW_DAYS=48, MIN_ACCOUNTS=1,      # a 48-hour credit window (g, 2026-12-02)
    CAP_MILLI_PER_SEC=40_000, FLOOR_MILLI=1_000, HOLD_BLOCKS=1_440,                   # 12-hour hold, 24 hours of drip (g, 2026-12-04)
    VAULT_DRIP_BLOCKS=2_880, MIN_FEE=1_000_000, MAX_TXS=80,     # fee 0.01 GOOSE (g, 2026-12-02)
    MAX_SPLIT=1_024, MAX_NEW_MEMBERS=16,
    MAX_BODY_BYTES=524_288, MAX_WEIGHT=1_000_000_000,
    EPOCH_BLOCKS=4_096, SCI_TEAM=79, MAX_SNAP_ENTRIES=2_048, MAX_SNAP_CONFIRMS=2_048, MAX_ORACLES=8,
    ORACLE_DELAY_BLOCKS=20_160, REBIND_BLOCKS=20_160, SNAP_AGE_BLOCKS=240, SPREAD_DAYS=24, ORACLE_K=2,
    POW_LIMIT=MAX >> 8,
)


def get_params(net_id, *, admin_pk=None, genesis_time=None, start_target=None,
               genesis_height=None, oracle_keys=None, first_state=None, dev_addr=None, launch_seed=None, **overrides):
    """The parameters of one network (06 §1).

    goosecoin-3 has launch values that are 'set at launch': its ADMIN_PK, DEV_ADDR and three ORACLE_KEYS
    are built in (spec/launch-keys.json; tests may give others), GENESIS_TIME must be given, and the
    public test keys are refused. goosecoin-3 starts with
    fresh balances, from the empty first state at height 0 (05 §5), so it takes no GENESIS_HEIGHT
    and no first state. goosecoin-3-test and goosecoin-3-rehearsal use the public test keys; any
    other value may be overridden by keyword (tests do this). goosecoin-3-xmrig is the rehearsal's values
    with HEADER_FORMAT 2 and its own built-in GENESIS_TIME.

    goosecoin-main is the main chain: goosecoin-3's values with DAY_BLOCKS 2,880, WINDOW_DAYS 7,
    MIN_ACCOUNTS 3 and no dev share (DEV_SHARE 0), its own launch keys (spec/launch-keys-mainnet.json), GENESIS_TIME set at launch, and the
    same refusals as goosecoin-3 plus goosecoin-3's own launch keys, and a LAUNCH_SEED set at launch. goosecoin-main-rehearsal has
    goosecoin-main's values with the public test keys and a short payout day and vault (MAIN_REHEARSAL_SHORT)."""
    # SPEC-Q2: 06 §1 gives no value for ADMIN_PK, GENESIS_TIME and ORACLE_KEYS of goosecoin-3
    # ("set at launch"). Reading: goosecoin-3 must be given all three. The rehearsal
    # network has a GENESIS_TIME and a GENESIS_HEIGHT "chosen for each rehearsal"; it takes the test
    # network's 1,800,000,000 and 0 unless others are given.
    if net_id not in NETWORKS:
        raise ParamError(f"unknown network {net_id}")
    v = dict(_COMMON)
    v["NET_ID"] = net_id
    if net_id in MAIN_NETWORKS:
        v.update(MAIN_VALUES)
    if net_id == MAIN_REHEARSAL_NET:
        v.update(MAIN_REHEARSAL_SHORT)
    if net_id == "goosecoin-3-test":
        v["POW_ALGO"] = POW_TEST
        v["START_TARGET"] = MAX >> 11            # half the difficulty of 60-second blocks: same hash rate, 30 s
        v["GENESIS_TIME"] = 1_800_000_000
    else:
        v["POW_ALGO"] = POW_RANDOMX
        v["START_TARGET"] = MAX // 60_000        # about 2,000 hashes a second for one block in 30 s
        v["GENESIS_TIME"] = {"goosecoin-3-rehearsal": 1_800_000_000,
                             MAIN_REHEARSAL_NET: MAIN_REHEARSAL_GENESIS_TIME}.get(net_id)
    if net_id == "goosecoin-3-xmrig":
        # 06 §1: the goosecoin-3 values with the public test keys, the XMRig header and a built-in time
        v["GENESIS_TIME"] = XMRIG_GENESIS_TIME
        v["HEADER_FORMAT"] = HEADER_XMRIG
    v["GENESIS_HEIGHT"] = 0
    if net_id == "goosecoin-3":
        # the launch keys are built in (spec/launch-keys.json); GENESIS_TIME is set at launch
        if genesis_time is None:
            genesis_time = LAUNCH_GENESIS_TIME
        if genesis_time is None:
            raise ParamError("goosecoin-3 needs GENESIS_TIME (set at launch)")
        if genesis_height not in (None, 0) or first_state is not None:
            raise ParamError("goosecoin-3 starts from the empty first state at height 0 (05 §5)")
        v["ADMIN_PK"], v["DEV_ADDR"], v["ORACLE_KEYS"] = launch_keys()
    elif net_id == MAIN_NET:
        # the main chain's launch keys are built in (spec/launch-keys-mainnet.json); GENESIS_TIME is set at launch
        if genesis_time is None:
            genesis_time = MAIN_GENESIS_TIME
        if genesis_time is None:
            raise ParamError("goosecoin-main needs GENESIS_TIME (set at launch)")
        if launch_seed is None and MAIN_LAUNCH_SEED is not None:
            launch_seed = bytes.fromhex(MAIN_LAUNCH_SEED)
        if launch_seed is None:
            raise ParamError("goosecoin-main needs LAUNCH_SEED (set at launch)")
        if genesis_height not in (None, 0) or first_state is not None:
            raise ParamError("goosecoin-main starts from the empty first state at height 0 (05 §5)")
        v["ADMIN_PK"], v["DEV_ADDR"], v["ORACLE_KEYS"] = main_launch_keys()
    else:
        pk, _, _ = public_test_keys()
        v["ADMIN_PK"] = pk
        v["DEV_ADDR"] = public_dev_address()      # the public dev secret's address is the dev wallet on the test networks
        v["ORACLE_KEYS"] = tuple(k for k, _ in public_oracle_keys())
    if admin_pk is not None:
        v["ADMIN_PK"] = admin_pk
    if dev_addr is not None:
        if not isinstance(dev_addr, (bytes, bytearray)):
            raise ParamError("dev_addr must be 32 bytes")
        v["DEV_ADDR"] = bytes(dev_addr)
    if genesis_time is not None:
        v["GENESIS_TIME"] = genesis_time
    if launch_seed is not None:
        v["LAUNCH_SEED"] = bytes(launch_seed)
    if genesis_height is not None:
        v["GENESIS_HEIGHT"] = genesis_height
    if oracle_keys is not None:
        v["ORACLE_KEYS"] = tuple(oracle_keys)
    if start_target is not None:
        v["START_TARGET"] = start_target
    v.update(overrides)
    if "VERSION_SCHEDULE" not in v:
        v["VERSION_SCHEDULE"] = ((v["GENESIS_HEIGHT"], 1),)
    if first_state is not None:
        v["FIRST_STATE"] = first_state
    return Params(**v)


def params_for_test(**overrides):
    """goosecoin-3-test, optionally with shortened values."""
    return get_params("goosecoin-3-test", **overrides)
