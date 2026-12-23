#!/bin/bash
# The wallet core against real Rust nodes on the loopback address (CI, Linux):
#   1. a node alone mines to wallet A (password-protected); A sends 0.5 GOOSE to wallet B (no password)
#   2. a goose pool node and a member node that mines with B's sign-in (--join-pool --signin): B is paid
# plus the refusals: a wrong password, a key file that exists, the words giving the same address.
# Usage: e2e.sh TARGET_DIR (holding goosenode and goosewallet); needs curl and python3.
set -euo pipefail
BIN=$(cd "${1:-target/release}" && pwd)
R=$(mktemp -d)
PIDS=()
cleanup() { for p in "${PIDS[@]:-}"; do kill "$p" 2>/dev/null || true; done; }
trap cleanup EXIT
fail() { echo "FAIL: $*"; for f in "$R"/*.log; do echo "== $f"; tail -20 "$f"; done; exit 1; }
j() { python3 -c "import json,sys; d=json.load(sys.stdin); print(d$1)"; }
free_port() { python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])'; }

# a test chain that starts two minutes ago, with blocks of about 128 hashes
MAXV=$(python3 -c 'print((1<<256)-1)')
T=(--test-param "START_TARGET=$(python3 -c "print($MAXV>>7)")" --test-param "POW_LIMIT=$(python3 -c "print($MAXV>>4)")"
   --genesis-time $(( $(date +%s) - 120 )))
W() { "$BIN/goosewallet" "$@" "${T[@]}"; }
node() { local name=$1; shift; "$BIN/goosenode" --net goosecoin-3-test --data "$R/$name" "$@" "${T[@]}" \
           > "$R/$name.out" 2> "$R/$name.log" & PIDS+=($!); }
wait_for() { local what=$1 secs=$2; shift 2; for _ in $(seq 1 "$secs"); do if "$@"; then return 0; fi; sleep 1; done; fail "$what"; }

export GOOSE_WALLET_PASSWORD=correct-horse-battery
GOOSE_WALLET_PASSWORD=short W --file "$R/s.json" new > "$R/x" && fail "a 5-character password was accepted" || true
grep -q "at least 10 characters" "$R/x" || fail "short password answer: $(cat "$R/x")"
[ ! -e "$R/s.json" ] || fail "a key file was written with a short password"
[ "$(W --file "$R/a.json" new | j '["words"].count(" ")')" = 23 ] || fail "24 words"
W --file "$R/b.json" new --no-password > /dev/null
AHEX=$(W --file "$R/a.json" address | j '["hex"]')
B=$(W --file "$R/b.json" address | j '["address"]')
[ "$(stat -c %a "$R/a.json")" = 600 ] || fail "key file mode"

echo "1. mining alone to A, then A sends to B"
P=$(free_port); N1=http://127.0.0.1:$P
node alone --listen 127.0.0.1:$P --alone --mine "$AHEX" --threads 2
wait_for "blocks mined alone" 120 bash -c "[ \$(curl -sf $N1/api/status | python3 -c 'import json,sys;print(json.load(sys.stdin)[\"height\"])' || echo -1) -ge 3 ]"
W --file "$R/a.json" --node "$N1" balance | j '["goose"]'
S=$(W --file "$R/a.json" --node "$N1" send "$B" 0.5)
[ "$(echo "$S" | j '["ok"]')" = True ] || fail "send: $S"
got_b() { [ "$(W --file "$R/b.json" --node "$N1" balance | j '["balance"]')" = 50000000 ]; }
wait_for "B received 0.5" 90 got_b
[ "$(W --file "$R/a.json" --node "$N1" balance | j '["nonce"]')" = 1 ] || fail "A's nonce"
echo "   sent $(echo "$S" | j '["id"]')"
kill "${PIDS[0]}"

echo "2. a goose pool, and a member mining with B's sign-in"
W --file "$R/op.json" new --no-password > /dev/null
OP=$(W --file "$R/op.json" address | j '["hex"]')
W --file "$R/b.json" signin pool.example --hours 3 > "$R/signin.json"
P1=$(free_port); P2=$(free_port); NP=http://127.0.0.1:$P1
node pool --listen 127.0.0.1:$P1 --public --alone --allow-private-peers --pool-name pool.example --pool-operator "$OP"
sleep 2
node member --listen 127.0.0.1:$P2 --peer "$NP" --allow-private-peers --join-pool "$NP" --signin "$R/signin.json" --threads 2
paid_b() { [ "$(W --file "$R/b.json" --node "$NP" balance | j '["balance"]')" != 0 ]; }
wait_for "B paid by the pool" 180 paid_b
echo "   B: $(W --file "$R/b.json" --node "$NP" balance | j '["goose"]') GOOSE (the pool's chain starts fresh)"

echo "3. refusals and the words"
GOOSE_WALLET_PASSWORD=wrong W --file "$R/a.json" words > "$R/x" && fail "a wrong password opened the key file" || true
grep -q "wrong password" "$R/x" || fail "wrong password answer: $(cat "$R/x")"
W --file "$R/a.json" new --no-password > "$R/x" && fail "a key file was overwritten" || true
W --file "$R/a.json" words | j '["words"]' > "$R/words.txt"
[ "$(W --file "$R/a2.json" restore --no-password < "$R/words.txt" | j '["address"]')" = \
  "$(W --file "$R/a.json" address | j '["address"]')" ] || fail "the words gave another address"
echo "4. a BIP-39 passphrase (advanced, off by default)"
export GOOSE_WALLET_PASSPHRASE="long walk off a short pier"
PA=$(W --file "$R/p.json" new --passphrase | j '["address"]')
[ "$(W --file "$R/p.json" address | j '["passphrase"]')" = True ] || fail "the key file says passphrase"
W --file "$R/p.json" words | j '["words"]' > "$R/pwords.txt"
[ "$(W --file "$R/p2.json" restore --passphrase --no-password < "$R/pwords.txt" | j '["address"]')" = "$PA" ] \
  || fail "words and passphrase gave another address"
[ "$(W --file "$R/p3.json" restore --no-password < "$R/pwords.txt" | j '["address"]')" != "$PA" ] \
  || fail "the words alone opened a passphrase wallet"
GOOSE_WALLET_PASSPHRASE= W --file "$R/p4.json" new --passphrase > "$R/x" && fail "an empty passphrase was taken" || true
GOOSE_WALLET_PASSPHRASE=123456789 W --file "$R/p5.json" new --passphrase > "$R/x" && fail "a 9-character passphrase was taken" || true
grep -q "at least 10 characters" "$R/x" || fail "short passphrase answer: $(cat "$R/x")"
[ ! -e "$R/p5.json" ] || fail "a key file was written with a short passphrase"
# older shorter passphrases still restore via env var and stdin
PSHORT=$(GOOSE_WALLET_PASSPHRASE=x W --file "$R/p6.json" restore --passphrase --no-password < "$R/pwords.txt" | j '["address"]')
[ "$PSHORT" != "$PA" ] || fail "short passphrase restored the wrong wallet"
unset GOOSE_WALLET_PASSPHRASE
[ "$(printf '%s\nx\n' "$(cat "$R/pwords.txt")" | W --file "$R/p7.json" restore --passphrase --no-password | j '["address"]')" = "$PSHORT" ] \
  || fail "stdin short passphrase restore disagreed with env var"
echo "wallet end to end: ok"
