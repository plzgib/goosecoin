#!/usr/bin/env python3
"""Repository policy check, run by CI on every push and pull request. It fails when a file breaks one of the
project's standing rules:

1. The wallet makes no sound. No audio code (Web Audio, <audio>, OS beeps, Python sound modules), no audio files,
   and no audio libraries in the Rust or JavaScript lock files.
2. Nothing private is published. No hosting-platform internal or deployment hostnames, no private working paths,
   no chat or webhook links, no private-key blocks or access tokens, and no e-mail addresses outside the
   example domains.

Usage: python3 -I tools/repo_policy.py [repository root]. Exit code 0 means every file passed.
A rule is changed only in a pull request that says why, in plain sight (CLAUDE.md: a PR never weakens its own checks).
"""
import os
import re
import subprocess
import sys

ROOT = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(__file__), ".."))
SELF = os.path.relpath(os.path.abspath(__file__), ROOT).replace(os.sep, "/")

AUDIO_FILES = re.compile(r"\.(wav|mp3|ogg|oga|flac|m4a|aac|opus|aiff?|midi?|weba|caf|wma)$", re.I)
AUDIO_CODE = [
    (re.compile(r"\b(webkit)?AudioContext\b"), "Web Audio"),
    (re.compile(r"\bnew\s+Audio\s*\("), "an Audio element"),
    (re.compile(r"<\s*audio\b", re.I), "an <audio> tag"),
    (re.compile(r"\bspeechSynthesis\b"), "speech output"),
    (re.compile(r"\b(PlaySound[AW]?|MessageBeep|sndPlaySound[AW]?)\b"), "a Windows sound call"),
    (re.compile(r"^\s*(import|from)\s+(winsound|playsound|simpleaudio|pyaudio|sounddevice|pygame)\b", re.M), "a Python sound module"),
    (re.compile(r"\bgoose\.sound\b"), "the old sound setting"),
]
AUDIO_CRATES = {"rodio", "cpal", "kira", "symphonia", "hound", "alsa", "alsa-sys", "coreaudio-rs", "coreaudio-sys",
                "oboe", "oddio", "awedio", "soloud", "fundsp", "web-audio-api", "minimp3", "lewton", "claxon"}
AUDIO_NPM = {"howler", "tone", "pizzicato", "soundjs", "wavesurfer.js", "standardized-audio-context"}

PRIVATE = [
    (re.compile(r"[a-z0-9-]+\.up\.rail" r"way\.app", re.I), "a hosting deployment hostname"),
    (re.compile(r"\.rail" r"way\.internal\b", re.I), "a hosting internal hostname"),
    (re.compile(r"/mnt/" r"project-files\b"), "a private working path"),
    (re.compile(r"claude\.ai/(artifact|code|project|chat)", re.I), "a private chat link"),
    (re.compile(r"discord(app)?\.com/api/web" r"hooks/", re.I), "a webhook link"),
    (re.compile(r"hooks\.slack\.com/", re.I), "a webhook link"),
    (re.compile(r"-----BEGIN [A-Z ]*PRIVATE" r" KEY-----"), "a private-key block"),
    (re.compile(r"\b(ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{30,}|\bgithub_pat_[A-Za-z0-9_]{30,}"), "a GitHub token"),
    (re.compile(r"\bsk-(ant-)?[A-Za-z0-9_-]{30,}"), "an API key"),
    (re.compile(r"\bAKIA[0-9A-Z]{16}\b"), "a cloud access key"),
]
# Lower-case words a line must hold before its patterns run (a cheap test first: the long lines of the test
# vectors are never run through a pattern that could backtrack).
HINTS = {
    "Web Audio": ("audiocontext",), "an Audio element": ("audio",), "an <audio> tag": ("audio",),
    "speech output": ("speechsynthesis",), "a Windows sound call": ("sound", "beep"),
    "a Python sound module": ("sound", "audio", "pygame"), "the old sound setting": ("goose.sound",),
    "a hosting deployment hostname": ("up.rail",), "a hosting internal hostname": ("rail",),
    "a private working path": ("/mnt/",), "a private chat link": ("claude.ai",),
    "a webhook link": ("hooks",), "a private-key block": ("private",),
    "a GitHub token": ("gh", "github_pat_"), "an API key": ("sk-",), "a cloud access key": ("akia",),
}
EMAIL = re.compile(r"\b[A-Za-z0-9._%+-]{1,64}@(?:[A-Za-z0-9-]{1,63}\.){1,8}[A-Za-z]{2,24}\b")
EMAIL_OK = re.compile(r"@(([a-z0-9-]+\.)*example(\.(com|org|net))?|users\.noreply\.github\.com|anthropic\.com)$", re.I)
# Places a rule may name what it forbids, with the reason.
ALLOW: set = set()
# E-mail addresses that may stand in one file, with the reason: (file, address).
ALLOW_EMAIL = {
    # The web wallet's vendored copy of @noble/ciphers (issue #116): its MIT licence names an author by
    # address, and the licence must be kept word for word with the code (web/vendor/VENDOR.json pins its hash).
    ("web/vendor/@noble/ciphers/LICENSE", "pornin@bolet.org"),
}


def files():
    out = subprocess.run(["git", "-C", ROOT, "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
                         capture_output=True, check=True).stdout
    return sorted(p for p in out.decode().split("\0") if p and os.path.isfile(os.path.join(ROOT, p)))


def main():
    bad = []
    for path in files():
        if path == SELF:
            continue
        if AUDIO_FILES.search(path):
            bad.append((path, 0, "an audio file"))
            continue
        try:
            text = open(os.path.join(ROOT, path), encoding="utf-8").read()
        except (UnicodeDecodeError, OSError):
            continue
        name = os.path.basename(path)
        if name == "Cargo.lock":
            for crate in re.findall(r'^name = "([^"]+)"', text, re.M):
                if crate in AUDIO_CRATES:
                    bad.append((path, 0, f"the audio crate {crate}"))
        if name in ("package.json", "package-lock.json"):
            for pkg in AUDIO_NPM:
                if re.search(r'"(node_modules/)?%s"\s*:' % re.escape(pkg), text):
                    bad.append((path, 0, f"the audio package {pkg}"))
        low = text.lower()
        rules = [(rx, what) for rx, what in AUDIO_CODE + PRIVATE if any(k in low for k in HINTS[what])]
        if not rules and "@" not in text:
            continue
        for n, line in enumerate(text.splitlines(), 1):
            ll = line.lower()
            for rx, what in rules:
                if any(k in ll for k in HINTS[what]) and rx.search(line) and (path, what) not in ALLOW:
                    bad.append((path, n, what))
            if "@" in line:
                for m in EMAIL.finditer(line):
                    if not EMAIL_OK.search(m.group(0)) and (path, m.group(0)) not in ALLOW_EMAIL:
                        bad.append((path, n, "an e-mail address"))
    for path, n, what in bad:
        print(f"{path}:{n}: {what}" if n else f"{path}: {what}")
    print(f"repository policy: {len(bad)} problem(s) in {len(files())} files")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
