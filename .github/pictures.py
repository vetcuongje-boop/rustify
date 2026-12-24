"""Temporary: sends a sheet of the pictures as annotations, for reading them without artifacts."""
import base64, io, sys
from pathlib import Path
from PIL import Image

step, half = int(sys.argv[1]), int(sys.argv[2])
names = open(".github/shots.txt").read().split("\n")[step].split()
images = [Image.open(f"shots/{n}.png").convert("RGB") for n in names if Path(f"shots/{n}.png").exists()]
sheet = Image.new("RGB", (sum(i.width + 8 for i in images), max(i.height for i in images)), "#444")
x = 0
for i in images:
    sheet.paste(i, (x, 0))
    x += i.width + 8
for quality in (62, 55, 48, 42, 36, 30, 25, 20, 15):
    out = io.BytesIO()
    sheet.save(out, "AVIF", quality=quality, speed=4)
    data = base64.b64encode(out.getvalue()).decode()
    if len(data) <= 46 * 4000:
        break
parts = [data[i:i + 4000] for i in range(0, len(data), 4000)]
for n, part in enumerate(parts[:46]):
    if n // 23 == half:
        print(f"::{('notice', 'warning', 'error')[n % 23 // 10]} title=pic {step} {n:02} of {len(parts)} q{quality}::{part}")
