#!/usr/bin/env bash
# Fails if a vendored submodule is not at exactly the commit listed in PINS.
set -eu
cd "$(dirname "$0")"
bad=0
while read -r name want; do
  name=${name%$'\r'}
  want=${want%$'\r'}
  [ -z "$name" ] && continue
  got=$(git -C "$name" rev-parse HEAD 2>/dev/null || echo missing)
  if [ "$got" = "$want" ]; then
    echo "ok       $name $got"
  else
    echo "MISMATCH $name: have $got, PINS says $want" >&2
    bad=1
  fi
done < PINS
exit $bad
