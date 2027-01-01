"""Lays out what clang and lld need of an SDK: python3 sdk.py <zig's lib/libc> <folder>

The headers and libSystem come from zig. The frameworks are stubs made from symbols.txt: names for
the linker, without any code. The real ones are on the device.
"""
import re
import shutil
import sys
from pathlib import Path

zig, sdk = Path(sys.argv[1]), Path(sys.argv[2])
if sdk.exists():
    shutil.rmtree(sdk)
lib = sdk / "usr/lib"
lib.mkdir(parents=True)
shutil.copytree(zig / "include/any-darwin-any", sdk / "usr/include")


def for_ios(found):
    """The list is that of macOS. On ARM both systems share it, apart from what only a Mac has."""
    arm = "arm64" in found[1] and "macos" in found[1]
    return f"targets: [ {'arm64-ios' if arm else 'x86_64-macos'} ]"


system = (zig / "darwin/libSystem.tbd").read_text()
system = re.sub(r"targets:\s*\[([^\]]*)\]", for_ios, system)
(lib / "libSystem.tbd").write_text(system)
for name in ("c", "m", "pthread", "dl"):
    (lib / f"lib{name}.tbd").symlink_to("libSystem.tbd")


def stub(path, install_name, names):
    classes = [n.removeprefix("_OBJC_CLASS_$_") for n in names if n.startswith("_OBJC_CLASS_$_")]
    symbols = [n for n in names if not n.startswith("_OBJC_CLASS_$_")]
    text = f"--- !tapi-tbd\ntbd-version: 4\ntargets: [ arm64-ios ]\ninstall-name: '{install_name}'\n"
    text += "current-version: 1\ncompatibility-version: 1\n"
    if names:
        text += "exports:\n  - targets: [ arm64-ios ]\n"
        for key, some in (("symbols", symbols), ("objc-classes", classes)):
            if some:
                text += f"    {key}: [ {', '.join(repr(n) for n in some)} ]\n"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text + "...\n")


libraries, names = {}, None
for line in (Path(__file__).parent / "symbols.txt").read_text().splitlines():
    line = line.split("#")[0].strip()
    if line.startswith("["):
        names = libraries.setdefault(line.strip("[]"), [])
    elif line:
        names += line.split()
for name, names in libraries.items():
    if name.startswith("lib"):
        stub(lib / f"{name.split('.')[0]}.tbd", f"/usr/lib/{name}", names)
    else:
        folder = f"System/Library/Frameworks/{name}.framework"
        stub(sdk / folder / f"{name}.tbd", f"/{folder}/{name}", names)
