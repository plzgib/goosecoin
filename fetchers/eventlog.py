"""The file each fetcher writes its events to (PROTOCOL.md section 7), with a limit on its size, and the lines a
fetcher says on stdout or stderr."""
import json
import os

MAX_BYTES = 16 * 1024 * 1024             # events.jsonl; an events.jsonl.1 from before this limit can be larger
MAX_LINE = 128 * 1024                    # the longest real line, a check that names 8,192 user IDs, is about 98 kB


def say(text, file):
    """One line on stdout or stderr. Either can be a file on a full disk: that must not end the program."""
    try:
        print(text, file=file, flush=True)
    except OSError:
        pass


class EventLog:
    """Takes one JSON object per write, as a line. A line that would bring the file over max_bytes starts a new
    one: the full file becomes PATH.1, in place of the one before. The caller does the locking."""

    def __init__(self, path, max_bytes=MAX_BYTES):
        self.path, self.max_bytes = path, max_bytes
        try:
            self.f = self._open()
        except OSError:                      # a full disk must not keep the program from starting
            self.f = None

    def _open(self):
        return open(self.path, "a", buffering=1, newline="\n")

    def write(self, line):
        if len(line) > MAX_LINE:
            d = json.loads(line)
            line = json.dumps({"ev": d["ev"], "vt": d["vt"], "too_long": len(line)}) + "\n"
        if self.f is None:                   # the open at the start, or the last change of files, failed
            self.f = self._open()
        if os.fstat(self.f.fileno()).st_size + len(line) > self.max_bytes:
            f, self.f = self.f, None
            f.close()
            try:
                os.replace(self.path, self.path + ".1")
            except FileNotFoundError:
                pass                         # somebody took the file away: nothing to keep
            self.f = self._open()
        self.f.write(line)
