"""python3 -m goosenode --net <name> --data <folder> [...]: the command line of the node."""
import argparse
import logging
import os
import signal
import sys

DEFAULT_PORT = 8470
NETS = ("goosecoin-3-test", "goosecoin-3-rehearsal")


class UsageError(Exception):
    pass


def parser():
    ap = argparse.ArgumentParser(prog="python3 -m goosenode", description="A goosecoin-3 node.")
    ap.add_argument("--net", required=True, help="goosecoin-3-test or goosecoin-3-rehearsal")
    ap.add_argument("--data", required=True, help="the folder of the node's files")
    ap.add_argument("--listen", help=f"host:port (default 127.0.0.1:{DEFAULT_PORT}; with --public 0.0.0.0:{DEFAULT_PORT})")
    ap.add_argument("--public", action="store_true", help="answer /p2p/ to other nodes (a home node asks and is not asked)")
    ap.add_argument("--peer", action="append", default=[], metavar="ADDRESS", help="a peer to ask, like https://host:port")
    ap.add_argument("--first-state", metavar="FILE", help="the state file of the first block")
    ap.add_argument("--checkpoint", action="append", default=[], metavar="HEIGHT:ID", help="a release checkpoint")
    ap.add_argument("--min-work", default="0", metavar="N", help="the minimum chain work of a release")
    ap.add_argument("--proxy", action="append", default=[], metavar="ADDRESS",
                    help="the address of a reverse proxy whose X-Forwarded-For is believed")
    ap.add_argument("--allow-private-peers", action="store_true", help="for a test network on one machine")
    ap.add_argument("--origin", action="append", default=[], metavar="ORIGIN", help="a web page allowed on /local/")
    ap.add_argument("--alone", action="store_true",
                    help="the first node of a network, or a public node others come to: it is ready without "
                         "having heard a peer")
    ap.add_argument("--clock-offset", type=int, default=0, metavar="SECONDS",
                    help="seconds added to the clock (rehearsals on a machine whose clock is before the genesis time)")
    ap.add_argument("--sync-every", type=float, default=None, metavar="SECONDS",
                    help="how often peers are asked (default 5; for rehearsals)")
    ap.add_argument("--rate-scale", type=float, default=1.0, metavar="X",
                    help="multiplies the per-address request rates of INTERFACE §6 (rehearsals on one machine, where "
                         "every node has the address 127.0.0.1)")
    ap.add_argument("--no-discovery", action="store_true",
                    help="do not learn peers from the `peers` answers of other nodes (the named peers only)")
    ap.add_argument("--silence", type=int, default=None, metavar="SECONDS",
                    help="seconds without an answer from a peer before the node is not ready (default 60)")
    ap.add_argument("--mine", metavar="ADDRESS",
                    help="mine alone to this address (64 hex digits); only while the node is ready: in step with "
                         "the chain and heard by a peer, or started --alone")
    ap.add_argument("--threads", type=int, default=1, metavar="N", help="threads that mine (default 1)")
    ap.add_argument("--pool-name", metavar="NAME",
                    help="run the goose pool (/pool/, INTERFACE §4) under this name: the pool's public address as "
                         "its members type it, lowercase, without scheme or port; with --pool-operator")
    ap.add_argument("--pool-operator", metavar="ADDRESS",
                    help="the address a block of the pool pays when no member has a share yet (64 hex digits)")
    ap.add_argument("--join-pool", metavar="ADDRESS",
                    help="mine for the goose pool at this address (https://host:port, or http:// to a pool on this "
                         "machine); with --signin")
    ap.add_argument("--signin", metavar="FILE",
                    help="the sign-in the wallet signed for that pool: a JSON object with the fields of /pool/hello")
    ap.add_argument("--test-param", action="append", default=[], metavar="NAME=N",
                    help="goosecoin-3-test only: a variant with this number changed (a network of its own, with its "
                         "own chain id; for rehearsals of mining and the pool with short blocks)")
    ap.add_argument("--genesis-time", type=int, default=None, metavar="SECONDS",
                    help="goosecoin-3-test only: the time of the first block, in seconds since 1970 (a network of "
                         "its own, with its own chain id; for a private test network that starts now instead of "
                         "a --clock-offset)")
    return ap


TEST_PARAMS = ("BLOCK_TIME", "RETARGET_WINDOW", "ASERT_HALF_LIFE", "DAY_BLOCKS", "WINDOW_DAYS", "HOLD_BLOCKS",
               "VAULT_DRIP_BLOCKS", "EMISSION_K", "MAX_SPLIT", "MAX_NEW_MEMBERS", "START_TARGET", "POW_LIMIT",
               "SNAP_AGE_BLOCKS", "ORACLE_DELAY_BLOCKS", "REBIND_BLOCKS")


def hex_address(text, opt):
    if text is None or len(text) != 64 or any(ch not in "0123456789abcdef" for ch in text):
        raise UsageError(f"{opt} wants an address as 64 lowercase hex digits")
    from goose3.params import is_reserved
    a = bytes.fromhex(text)
    if is_reserved(a):
        raise UsageError(f"{opt} wants a plain address, not a reserved one")
    return a


def split_listen(text, public):
    if text is None:
        return ("0.0.0.0" if public else "127.0.0.1"), DEFAULT_PORT
    host, sep, port = text.rpartition(":")
    if not sep or not port.isdigit() or not 0 <= int(port) <= 65535 or not host:
        raise UsageError(f"--listen wants host:port, not {text!r}")
    return host.strip("[]"), int(port)


def is_loopback(host):
    import ipaddress
    if host == "localhost":
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def lock_folder(path):
    """A lock the system frees when the process dies: two nodes on one folder have corrupted a
    chain file before. Returns the open file (keep it open)."""
    f = open(os.path.join(path, "node.lock"), "a+")
    try:
        if os.name == "nt":
            import msvcrt
            f.seek(0)
            msvcrt.locking(f.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(f.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        f.close()
        raise UsageError("another node is using this data folder; two nodes on one folder would corrupt it") from None
    f.seek(0)
    f.truncate()
    f.write(f"{os.getpid()}\n")
    f.flush()
    return f


def _file_height(data):
    """The height in a state file's head (05 §6), or None if the head is too short to hold it; the
    full checks are read_state's."""
    import struct
    if len(data) < 13:
        return None
    n = data[12]
    if len(data) < 13 + n + 8:
        return None
    return struct.unpack_from("<Q", data, 13 + n)[0]


def build(args):
    """Everything that can be refused before a file is touched. Returns a dict for `run`."""
    from goose3.params import get_params
    if args.net == "goosecoin-3":
        raise UsageError("goosecoin-3 has launch values that do not exist yet (06 §1: admin key, "
                         "oracle keys and first time are set at launch), so this node does not start on "
                         "it. Use goosecoin-3-test or goosecoin-3-rehearsal.")
    if args.net not in NETS:
        raise UsageError(f"unknown network {args.net!r}; the networks are {', '.join(NETS)}")
    host, port = split_listen(args.listen, args.public)
    if not args.public and not is_loopback(host):
        raise UsageError("without --public the node listens on the loopback address only")
    from goosenode.net.wire import peer_address
    for u in args.peer:
        if peer_address(u) is None:
            raise UsageError(f"--peer wants an address like https://host:port, not {u!r}")
    checkpoints = []
    for c in args.checkpoint:
        h, sep, i = c.partition(":")
        if not sep or not h.isdigit() or len(i) != 64 or any(ch not in "0123456789abcdef" for ch in i):
            raise UsageError(f"--checkpoint wants HEIGHT:ID with the id as 64 lowercase hex digits, not {c!r}")
        checkpoints.append((int(h), bytes.fromhex(i)))
    if not args.min_work.isdigit():
        raise UsageError("--min-work wants a decimal number")
    import ipaddress
    for pr in args.proxy:
        try:
            ipaddress.ip_address(pr)
        except ValueError:
            raise UsageError(f"--proxy wants the IP address of the proxy, not {pr!r}") from None
    first = None
    if args.first_state:
        try:
            with open(args.first_state, "rb") as f:
                first = f.read()
        except OSError as e:
            raise UsageError(f"cannot read --first-state: {e.strerror}") from None
    if args.sync_every is not None and not 0.05 <= args.sync_every <= 3600:
        raise UsageError("--sync-every wants seconds between 0.05 and 3600")
    if not 0.01 <= args.rate_scale <= 1000:
        raise UsageError("--rate-scale wants a number between 0.01 and 1000")
    mine = None if args.mine is None else hex_address(args.mine, "--mine")
    if not 1 <= args.threads <= 1024:
        raise UsageError("--threads wants a number between 1 and 1024")
    pool = None
    if (args.pool_name is None) != (args.pool_operator is None):
        raise UsageError("--pool-name and --pool-operator go together")
    if args.pool_name is not None:
        n = args.pool_name
        if (not n or len(n) > 128 or not n.isascii() or n != n.lower() or any(c in n for c in "/\\:?#@")
                or any(c.isspace() for c in n)):
            raise UsageError("--pool-name is the pool's address as members type it: lowercase, no scheme, port, "
                             "path or blank")
        pool = (n, hex_address(args.pool_operator, "--pool-operator"))
    join = None
    if (args.join_pool is None) != (args.signin is None):
        raise UsageError("--join-pool and --signin go together")
    if args.join_pool is not None:
        from goosenode.net.mining import read_hello, signin_url_ok
        from goosenode.net.wire import Refused, parse_object
        if mine is not None:
            raise UsageError("--mine and --join-pool: one or the other")
        if peer_address(args.join_pool) is None:
            raise UsageError(f"--join-pool wants an address like https://host:port, not {args.join_pool!r}")
        if not signin_url_ok(args.join_pool):
            raise UsageError("--join-pool: a sign-in is sent only over https, or to a pool on this machine")
        try:
            with open(args.signin, "rb") as f:
                hello = read_hello(parse_object(f.read(65536), 4))
        except OSError as e:
            raise UsageError(f"cannot read --signin: {e.strerror}") from None
        except Refused as e:
            raise UsageError(f"--signin is not a sign-in: {e.detail}") from None
        join = (args.join_pool, hello)
    over = {}
    for t in args.test_param:
        if args.net != "goosecoin-3-test":
            raise UsageError("--test-param is for goosecoin-3-test only")
        k, sep, v = t.partition("=")
        if not sep or k not in TEST_PARAMS or not v or not v.isascii() or not v.isdigit():
            raise UsageError(f"--test-param wants NAME=N with NAME one of {', '.join(TEST_PARAMS)}, not {t!r}")
        try:
            n = int(v)
        except ValueError:
            raise UsageError(f"--test-param: {k} is too large") from None
        if k not in ("START_TARGET", "POW_LIMIT") and n >= (1 << 64):
            raise UsageError(f"--test-param: {k} is too large")
        over[k] = n
    if args.genesis_time is not None:
        if args.net != "goosecoin-3-test":
            raise UsageError("--genesis-time is for goosecoin-3-test only")
        if not 0 < args.genesis_time < 2 ** 63:
            raise UsageError("--genesis-time wants seconds since 1970")
        over["genesis_time"] = args.genesis_time
    from goose3.errors import ParamError
    try:
        params = get_params(args.net, **over)
    except (ParamError, ValueError, TypeError) as e:
        raise UsageError(f"--test-param: {e}") from None
    if first is not None:
        # the first block commits to the root of the first state (06 §2): the network's first block
        # is built on the state of the file (Params.FIRST_STATE, SPEC-Q6), and the core checks it again
        from goose3 import statefile
        from goose3.errors import StateFileError
        try:
            # a test network's first block sits at the height of the file's state (06 §1 GENESIS_HEIGHT),
            # so the state is read with that height
            h = _file_height(first)
            if h is not None:
                params = get_params(args.net, genesis_height=h, **over)
            state, h = statefile.read_state(params, first)
            params = get_params(args.net, genesis_height=h, first_state=state, **over)
            params.genesis_header
        except (StateFileError, ParamError, ValueError) as e:
            raise UsageError(f"--first-state is refused: {e}") from None
    return {"params": params, "host": host, "port": port, "checkpoints": checkpoints,
            "first": first, "min_work": int(args.min_work), "mine": mine, "pool": pool, "join": join}


def run(args, plan):
    from goose3.errors import NodeFault
    from goosenode import Core
    from goosenode.net.app import Node
    data = os.path.abspath(args.data)
    os.makedirs(data, mode=0o700, exist_ok=True)
    lock = lock_folder(data)
    log = logging.getLogger("goosenode")
    try:
        try:
            core = Core(plan["params"], data, first_state=plan["first"], checkpoints=plan["checkpoints"],
                        min_work=plan["min_work"])
        except NodeFault as e:
            log.critical("the node cannot start: %s", e)
            return 2
        from goosenode.net.clock import Clock
        from goosenode.net.limits import DEFAULT
        lim = DEFAULT.with_(RATE_READ=DEFAULT.RATE_READ * args.rate_scale, RATE_POST=DEFAULT.RATE_POST * args.rate_scale,
                            RATE_POOL=DEFAULT.RATE_POOL * args.rate_scale)
        if args.silence is not None:
            lim = lim.with_(SILENCE_SECONDS=args.silence)
        if args.sync_every is not None:
            lim = lim.with_(SYNC_EVERY=args.sync_every)
        node = Node(core, plan["params"], limits=lim, clock=Clock(args.clock_offset), host=plan["host"],
                    port=plan["port"], public=args.public, peers=args.peer, proxies=args.proxy,
                    allow_private_peers=args.allow_private_peers, origins=args.origin, data_dir=data,
                    alone=args.alone, discovery=not args.no_discovery)
        from goosenode.net.mining import Mining
        mining = Mining(node, threads=args.threads)       # /local/mining and /local/pool (INTERFACE §5)
        if plan["pool"] is not None:
            name, operator = plan["pool"]
            mining.serve_pool(operator, os.path.join(data, "pool"), name)
            log.info("the goose pool %s is open on /pool/", name)
        from goosenode.net.wire import Refused
        try:
            if plan["join"] is not None:
                mining.set_pool(*plan["join"])
                mining.set_mining(True, args.threads, None)
            if plan["mine"] is not None:
                mining.set_mining(True, args.threads, plan["mine"])    # with the node's ready function (INTERFACE §2)
        except Refused as e:
            mining.close()
            core.close()
            raise UsageError(f"mining: {e.detail}") from None
        signal.signal(signal.SIGINT, lambda *_: node.request_stop("SIGINT"))
        signal.signal(signal.SIGTERM, lambda *_: node.request_stop("SIGTERM"))
        node.start()
        try:
            import faulthandler
            faulthandler.register(signal.SIGUSR1, all_threads=True)      # a stack dump for the operator
        except (ImportError, AttributeError, ValueError):
            pass
        print(f"listening on {plan['host']}:{node.port}", flush=True)
        while not node.stop_event.wait(0.5):
            pass
        log.info("stopping: %s", node.stop_reason)
        node.stop()                                     # the core thread, and with it the mining ticks, ends first
        mining.close()
        return 2 if node.fault is not None else 0
    finally:
        lock.close()


def main(argv=None):
    ap = parser()
    args = ap.parse_args(argv)
    logging.basicConfig(level=getattr(logging, os.environ.get("GOOSENODE_LOG", "INFO").upper(), logging.INFO), stream=sys.stderr, format="%(asctime)s %(levelname)s %(message)s")
    try:
        plan = build(args)
        return run(args, plan)
    except UsageError as e:
        print(f"goosenode: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
