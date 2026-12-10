"""Runs fetchers/deploy/start.py as it is, but starts nothing: subprocess.Popen only records what it was asked to
start, time.sleep does not wait, and (when asked) the launch keys are swapped for public throwaway ones, so the
live-network paths can be walked without a real oracle secret. Used by test_start_matrix.py, never by a service.

    PROBE_OUT=<file>            where the Popen calls are written (JSON)
    PROBE_KEYS=throwaway|public the launch keys of goosecoin-3 and goosecoin-main become the public keys of
                                THROWAWAY_SECRETS | of goose3.params.ORACLE_SECRETS (the public test secrets)
    PROBE_NOPIN=1               the built-in first times of goosecoin-3 and goosecoin-main are None
"""
import json
import os
import runpy
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
START = os.path.join(ROOT, "fetchers", "deploy", "start.py")
sys.path.insert(0, os.path.join(ROOT, "chain3"))
from goose3 import crypto, params as P  # noqa: E402

THROWAWAY_SECRETS = [bytes([0x61 + i]) * 32 for i in range(3)]      # made up for these tests; control no funds

calls = []


class FakeProc:
    def __init__(self, args, **kw):
        env = kw.get("env") if kw.get("env") is not None else os.environ      # no env= means the child inherits
        calls.append({"args": [str(a) for a in args], "env": sorted(env.keys()),
                      "pythonpath": (kw.get("env") or {}).get("PYTHONPATH"), "cwd": kw.get("cwd")})

    def poll(self):
        return 0

    def terminate(self):
        pass


def main():
    keys = os.environ.pop("PROBE_KEYS", "")
    if keys:
        secrets = THROWAWAY_SECRETS if keys == "throwaway" else list(P.ORACLE_SECRETS)
        pks = tuple(sorted(crypto.wallet_keys(s)[0] for s in secrets))
        P.launch_keys = P.main_launch_keys = lambda: (b"", b"", pks)
    if os.environ.pop("PROBE_NOPIN", ""):
        P.LAUNCH_GENESIS_TIME = P.MAIN_GENESIS_TIME = None
    out = os.environ.pop("PROBE_OUT")
    subprocess.Popen = FakeProc
    time.sleep = lambda s: None
    sys.argv = [START]
    try:
        runpy.run_path(START, run_name="__main__")
    finally:
        json.dump(calls, open(out, "w"))


if __name__ == "__main__":
    main()
