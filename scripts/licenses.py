"""Collects the licenses of every crate built into tecta.exe.

    python scripts/licenses.py

Writes THIRD-PARTY-LICENSES/crates.txt from the crates in Cargo.lock.
"""
import collections
import json
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
NAMES = re.compile(r"^(licen[sc]e|copying|copyright|notice|unlicense|ofl|ufl)", re.I)
SKIP = {"tests", "test", "examples", "benches", "target"}
SOURCE = {".rs", ".py", ".toml", ".json", ".html", ".hbs"}
MIT = (ROOT / "LICENSE").read_text(encoding="utf-8").split("\n\n", 2)[2]

meta = json.loads(
    subprocess.run(
        ["cargo", "metadata", "--locked", "--format-version", "1",
         "--filter-platform", "x86_64-pc-windows-msvc"],
        cwd=ROOT, check=True, capture_output=True, encoding="utf-8",
    ).stdout
)
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
packages = {p["id"]: p for p in meta["packages"]}
root = meta["resolve"]["root"]
used, todo = set(), [root]
while todo:
    crate = todo.pop()
    if crate not in used:
        used.add(crate)
        todo += [d["pkg"] for d in nodes[crate]["deps"]
                 if any(k["kind"] != "dev" for k in d["dep_kinds"])]
used.discard(root)

texts = collections.defaultdict(list)
rows, bare = [], []
for crate in sorted((packages[i] for i in used), key=lambda p: (p["name"], p["version"])):
    label = f"{crate['name']} {crate['version']}"
    rows.append(f"{label}  |  {crate['license']}  |  {crate['repository'] or ''}".rstrip(" |"))
    folder = pathlib.Path(crate["manifest_path"]).parent
    found = False
    for file in sorted(folder.rglob("*")):
        inside = file.relative_to(folder)
        if (file.is_file() and NAMES.match(file.name) and file.suffix not in SOURCE
                and not SKIP & set(inside.parts[:-1])):
            text = file.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            if len(text) > 40:
                texts[text].append(label)
                found = True
    if not found:
        bare.append((label, crate["license"], crate["authors"]))

apache = next(t for t in texts if "TERMS AND CONDITIONS FOR USE" in t and "END OF TERMS" in t)
boost = next((t for t in texts if t.lower().startswith("boost software license")), None)
for label, spdx, authors in bare:
    who = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in authors) or f"the {label.split()[0]} authors"
    if "MIT" in spdx:
        texts[f"MIT License\n\nCopyright (c) {who}\n\n{MIT}".strip()].append(label)
    elif "Apache-2.0" in spdx:
        texts[apache].append(label)
    elif "BSL-1.0" in spdx and boost:
        texts[boost].append(label)
    else:
        raise SystemExit(f"No license text for {label} ({spdx})")

line = "=" * 78
out = ["Crates built into tecta.exe, their licenses and sources.",
       "Where a crate offers a choice of licenses, TECTA uses it under MIT where offered.",
       "", *rows]
for text, labels in sorted(texts.items(), key=lambda e: (-len(e[1]), e[1])):
    out += ["", line, *sorted(set(labels)), line, "", text]
target = ROOT / "THIRD-PARTY-LICENSES" / "crates.txt"
target.write_text("\n".join(out) + "\n", encoding="utf-8", newline="\n")
print(f"{len(rows)} crates, {len(texts)} texts, {len(bare)} without a file of their own")
