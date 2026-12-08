"""04 §2: next_target, and HeaderChain, the view of one chain's headers that the rules need
(ids, times and targets by height; chain work)."""
from .pow import work_of_target


def next_target_at(params, h, target_at, time_at):
    """The target the block at height h MUST carry (04 §2). target_at(i) and time_at(i) give the
    target (as an integer) and the time of the block at height i, for the heights the rule reads
    (GENESIS_HEIGHT + 1 .. h-1). Whole numbers only; avg * span needs more than 256 bits and Python
    does not mind."""
    r = h - params.GENESIS_HEIGHT                    # the number of the block counted from the first block
    if r <= 2:
        return params.START_TARGET
    if params.ASERT_HALF_LIFE and r > params.ASERT_ANCHOR:
        a = params.GENESIS_HEIGHT + params.ASERT_ANCHOR  # the anchor block
        return asert_target(params, target_at(a), time_at(h - 1) - time_at(a), (h - 1) - a)
    n = min(r - 2, params.RETARGET_WINDOW)
    total = 0
    for i in range(h - n, h):                      # T_(h-n) + ... + T_(h-1)
        total += target_at(i)
    avg = total // n
    want = params.BLOCK_TIME * n
    span = time_at(h - 1) - time_at(h - 1 - n)
    span = max(span, want // 2)
    span = min(span, want * 2)
    return max(1, min(params.POW_LIMIT, avg * span // want))


def asert_target(params, anchor_target, time_delta, height_delta):
    """04 §2 (issue 29): the ASERT rule (aserti3-2d of Bitcoin Cash): the anchor's target times
    2^((time_delta - BLOCK_TIME * height_delta) / ASERT_HALF_LIFE), with 2^x for x in [0, 1) by a cubic in 16-bit
    fixed point. time_delta and height_delta run from the anchor block to the parent; floors throughout."""
    exponent = ((time_delta - params.BLOCK_TIME * height_delta) * 65536) // params.ASERT_HALF_LIFE
    shifts = exponent >> 16
    frac = exponent - (shifts << 16)                                    # 0 .. 65535
    factor = 65536 + ((195766423245049 * frac + 971821376 * frac * frac + 5127 * frac * frac * frac
                       + (1 << 47)) >> 48)                              # 65536 .. 131071
    if shifts >= 256:                                                   # at least 2^256: past any POW_LIMIT
        return params.POW_LIMIT
    t = anchor_target * factor                                          # below 2^273
    t = t << (shifts - 16) if shifts >= 16 else t >> (16 - shifts)     # = (t * 2^shifts) // 2^16
    return max(1, min(params.POW_LIMIT, t))


class HeaderChain:
    """Heights GENESIS_HEIGHT .. tip of one chain. `parent` arguments of the rules are a HeaderChain whose tip
    is the parent block P."""

    def __init__(self, params):
        self.params = params
        g = params.genesis_header
        self.g0 = params.GENESIS_HEIGHT
        self.ids = [params.CHAIN_ID]
        self.times = [params.GENESIS_TIME]
        self.targets = [params.START_TARGET]
        self.work = 0                       # chain work counts heights GENESIS_HEIGHT + 1 .. tip (04 §4)

    @property
    def tip_height(self):
        return self.g0 + len(self.ids) - 1

    def target_at(self, height):
        return self.targets[height - self.g0]

    def time_at(self, height):
        return self.times[height - self.g0]

    def id_at(self, height):
        return self.ids[height - self.g0]

    @property
    def tip_time(self):
        return self.times[-1]

    @property
    def tip_id(self):
        return self.ids[-1]

    @property
    def tip_target(self):
        return self.targets[-1]

    def next_target(self):
        """next_target(P) with P the tip (04 §2), as an integer."""
        h = self.tip_height + 1
        return next_target_at(self.params, h, self.target_at, self.time_at)

    def append(self, block_id, time, target):
        """Add the block that follows the tip. `target` is an integer."""
        self.ids.append(block_id)
        self.times.append(time)
        self.targets.append(target)
        self.work += work_of_target(target)

    def append_header(self, header, block_id):
        self.append(block_id, header.time, header.target_int)

    def copy(self):
        c = HeaderChain.__new__(HeaderChain)
        c.params = self.params
        c.g0 = self.g0
        c.ids, c.times, c.targets, c.work = list(self.ids), list(self.times), list(self.targets), self.work
        return c

    def truncated(self, height):
        """The same chain cut back to the block at `height` (a view of an older parent)."""
        c = HeaderChain.__new__(HeaderChain)
        c.params = self.params
        c.g0 = self.g0
        n = height - self.g0 + 1
        c.ids, c.times, c.targets = self.ids[:n], self.times[:n], self.targets[:n]
        c.work = sum(work_of_target(t) for t in c.targets[1:])
        return c

    @classmethod
    def synthetic(cls, params, tip_height, spacing=None):
        """A chain of the given height with times `spacing` apart (BLOCK_TIME by default) and every
        target START_TARGET, without any real blocks. For tests that start from a deep state."""
        spacing = params.BLOCK_TIME if spacing is None else spacing
        c = cls(params)
        for i in range(1, tip_height - params.GENESIS_HEIGHT + 1):
            c.append(params.H("block", i.to_bytes(8, "little") + b"synthetic"),
                     params.GENESIS_TIME + i * spacing, params.START_TARGET)
        return c
