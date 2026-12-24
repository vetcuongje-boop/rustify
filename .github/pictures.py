"""Temporary: sends small sheets of the pictures as annotations, for reading them without artifacts."""
import base64, glob, subprocess, sys, zlib

step = int(sys.argv[1])
shots = open(".github/shots.txt").read().split("\n\n")
names = [n for n in shots[step].split() if n] if step < len(shots) else []
files = [f for n in names for f in sorted(glob.glob(f"target/ui-lab/shots/{n}.png"))]
if files:
    for quality in (55, 45, 35, 25, 15, 8):
        subprocess.run(["montage", *files, "-tile", "x1", "-geometry", "+6+0", "-gravity", "north", "-background", "#444", "sheet.png"], check=True)
        subprocess.run(["convert", "sheet.png", "-quality", str(quality), "-define", "webp:method=6", "sheet.webp"], check=True)
        data = base64.b64encode(open("sheet.webp", "rb").read()).decode()
        if len(data) <= 30 * 4000:
            break
    parts = [data[i:i + 4000] for i in range(0, len(data), 4000)]
    for n, part in enumerate(parts[:30]):
        print(f"::{('notice', 'warning', 'error')[n // 10]} title=pic {step} {n:02} of {len(parts)} q{quality}::{part}")
print(len(files), "pictures")
