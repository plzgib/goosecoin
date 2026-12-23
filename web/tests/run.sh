#!/bin/sh
# Runs the web wallet's tests with Node 20 or newer. The vendored files are found through web/node_modules,
# a link to web/vendor made here (never committed).
set -e
cd "$(dirname "$0")/.."
[ -L node_modules ] || [ -e node_modules ] || ln -s vendor node_modules
node tools/vendor.mjs --check
node tests/test_core.mjs
node tests/test_reads.mjs
node tests/test_sends.mjs
node tests/test_rtl.mjs
