#!/bin/sh
# Runs the shared web code's tests with Node 20 or newer. The vendored files are found through web/node_modules,
# a link to web/vendor made here (never committed).
set -e
cd "$(dirname "$0")/.."
node -e 'process.exit(+(parseInt(process.versions.node) < 20))' || { echo "run.sh: Node 20 or newer is needed, this is $(node --version 2>&1)"; exit 1; }
[ -L node_modules ] || [ -e node_modules ] || ln -s vendor node_modules
node tools/vendor.mjs --check
node tests/test_core.mjs
node tests/test_reads.mjs
node tests/test_screens.mjs
node tests/test_payouts.mjs
node tests/test_blocks.mjs
node tests/test_rtl.mjs
node tests/test_words.mjs
node tests/test_explorer.mjs
node tests/test_proof.mjs
node tests/test_chart.mjs
node tests/test_round.mjs
node tests/test_faucet.mjs
node tests/test_site.mjs
