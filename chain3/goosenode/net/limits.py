"""Every number of INTERFACE §6 and of the brief of part C, each with its section, in one place.
Tests may give the server a NetLimits with other values; nothing else in net/ holds a number."""
from dataclasses import dataclass, replace


@dataclass(frozen=True)
class NetLimits:
    # INTERFACE §6: sizes of a request body
    BODY_MAX: int = 1_200_000          # the largest body of any call
    BODY_ENTRY: int = 600_000          # a transaction or snapshot call
    BODY_SMALL: int = 16_384           # locate, /local/ calls
    # brief, "The server": the shape of a request
    REQUEST_LINE_MAX: int = 2_048
    HEADER_LINE_MAX: int = 2_048
    HEADER_LINES_MAX: int = 64
    QUERY_MAX: int = 512
    JSON_DEPTH_MAX: int = 4
    # INTERFACE §6: deadlines in seconds, each for the whole stage
    HEAD_SECONDS: float = 5.0
    BODY_SECONDS: float = 20.0
    WRITE_SECONDS: float = 20.0
    IDLE_SECONDS: float = 30.0
    HANDLER_SECONDS: float = 40.0      # a worker waits this long for the core thread (brief: own)
    # INTERFACE §6: connections
    CONN_MAX: int = 256
    CONN_PER_ADDR: int = 16
    WORKERS: int = 32                  # brief: "a pool of workers for connections (default 32)"
    # INTERFACE §6: rates per address, requests a second, burst twice that
    RATE_READ: float = 30.0
    RATE_POST: float = 5.0
    RATE_POOL: float = 100.0           # INTERFACE §6: /pool/ calls, apart; the pool's own bounds of §4 come on top
    BURST_FACTOR: float = 2.0
    TABLE_ADDRS: int = 100_000         # brief: tables of addresses with a bound, oldest out
    # INTERFACE §6: penalty points
    BAN_POINTS: int = 100
    BAN_SECONDS: int = 24 * 3600
    # memory in flight (brief: a stranger must not fill the node's memory)
    BODY_BUDGET: int = 96 * 1024 * 1024        # bytes of request bodies being read, all together
    ANSWER_BUDGET: int = 128 * 1024 * 1024     # bytes of answers waiting to be written, all together
    ANSWER_PER_ADDR: int = 24 * 1024 * 1024    # the same, for one address
    # INTERFACE §2: bounds of a call
    HEADERS_MAX: int = 3_000
    LOCATE_IDS_MAX: int = 64
    BLOCKS_BYTES_MAX: int = 4_000_000
    WAITING_MAX: int = 5_008             # GET /p2p/waiting: every list (5,000 sends, 8 admin entries)
    PEERS_ANSWER_MAX: int = 32
    API_WAITING_MAX: int = 500
    AGENT_MAX: int = 64
    HEADER_HEX: int = 194 * 2          # a header is 194 bytes (01 §6)
    # jobs: the bounded queues, by class (brief, "Shape")
    QUEUE_CONTROL: int = 64
    QUEUE_BLOCKS: int = 256
    QUEUE_ENTRIES: int = 1_024
    QUEUE_READS: int = 1_024
    STARVE_SECONDS: float = 2.0        # a class whose first job waited this long gets a turn
    # peers and sync (brief, "Peers and sync")
    PEERS_OUT: int = 8
    PEER_FAILS: int = 5
    PEER_POINTS: int = 100
    PEER_QUEUE: int = 64               # news waiting for one peer
    PEERS_KNOWN: int = 256
    SYNC_EVERY: float = 5.0
    SILENCE_SECONDS: int = 60          # no peer heard for this long: alarm and not ready
    # requests the node makes (INTERFACE §2, "Requests a node makes")
    CLIENT_HEAD_SECONDS: float = 5.0
    CLIENT_BODY_SECONDS: float = 20.0
    CLIENT_TOTAL_SECONDS: float = 30.0

    def with_(self, **kw):
        return replace(self, **kw)


DEFAULT = NetLimits()
