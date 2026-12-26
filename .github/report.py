"""Turns the errors of a build log into annotations, which can be read without opening the log.

GitHub cuts an annotation at 4096 characters and keeps ten of a kind per step.
"""
import re
import sys

NOISE = ("Checking ", "Compiling ", "Downloading ", "Downloaded ", "Updating ", "Locking ", "Adding ", "Fresh ")
log = re.sub(r"\x1b\[[0-9;]*m", "", open(sys.argv[1], errors="replace").read())
lines = [l for l in log.splitlines() if not l.strip().startswith(NOISE) and ": warning: " not in l and l.strip()]
parts, part = [], ""
for line in lines[-300:]:
    line = line[:600] + "\n"
    if len(part) + len(line) > 3300:
        parts.append(part)
        part = ""
    part += line
parts.append(part)
for n, part in enumerate(parts[-8:]):
    text = part.replace("%", "%25").replace("\r", "").replace("\n", "%0A")
    print(f"::error title={sys.argv[2]} {n + 1}::{text}")
