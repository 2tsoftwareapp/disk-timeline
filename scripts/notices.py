"""Writes the licences of everything built into the program for one target.

Usage: python notices.py TARGET-TRIPLE OUTPUT-FILE
"""
import json
import pathlib
import subprocess
import sys

target, out = sys.argv[1], pathlib.Path(sys.argv[2])
root = pathlib.Path(__file__).resolve().parent.parent
meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target], cwd=root))
built = {node["id"] for node in meta["resolve"]["nodes"]}


def licences(folder):
    """A crate in a workspace may keep its licence at the top of the repository."""
    for place in [folder, *folder.parents][:4]:
        found = sorted(p for p in place.iterdir()
                       if p.is_file() and p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "THIRD_PARTY")))
        if found:
            return found
    return []


texts = {}
names = []
for package in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    if package["id"] not in built or package["name"] == "disk-timeline":
        continue
    name = f'{package["name"]} {package["version"]}'
    names.append(f'{name}: {package["license"]}')
    for path in licences(pathlib.Path(package["manifest_path"]).parent):
        texts.setdefault(path.read_text(encoding="utf-8", errors="replace").strip(), []).append(name)
for path in sorted((root / "assets/fonts").glob("OFL-*.txt")):
    texts.setdefault(path.read_text(encoding="utf-8").strip(), []).append(path.stem.removeprefix("OFL-") + " font")

parts = ["Disk Timeline includes the following software and fonts.", "\n".join(names)]
parts += [f'{"=" * 70}\n{", ".join(users)}\n{"=" * 70}\n{text}' for text, users in texts.items()]
out.parent.mkdir(parents=True, exist_ok=True)
out.write_text("\n\n".join(parts) + "\n", encoding="utf-8")
