#!/usr/bin/env python3
"""Writes THIRD-PARTY.txt and ios/THIRD-PARTY.txt from the crates that end up in each app. Run after changing dependencies."""
import json, pathlib, subprocess
root = pathlib.Path(__file__).parent.parent
run = lambda *a: subprocess.check_output(["cargo", *a, "--locked"], cwd=root, text=True)
for target, to in [("aarch64-apple-darwin", "THIRD-PARTY.txt"), ("aarch64-apple-ios", "ios/THIRD-PARTY.txt")]:
    used = {tuple(l.split()[:2]) for l in run("tree", "-e", "normal", "--prefix", "none", "--target", target).splitlines() if l.strip()}
    texts = {}
    names = []
    for p in json.loads(run("metadata", "--format-version", "1"))["packages"]:
        if (p["name"], "v" + p["version"]) not in used or not p["source"]: continue
        names.append(f"{p['name']} {p['version']}  ({p['license']})  {p['repository']}")
        found = [f for f in sorted(pathlib.Path(p["manifest_path"]).parent.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "COPYING"))]
        pick = [f for f in found if "MIT" in f.name.upper()] or found
        # The objc2 family keeps its license only in its repository.
        if not pick and "madsmtm/objc2" in (p["repository"] or ""): pick = [root / "mac/licenses/objc2-MIT.txt"]
        if not pick: print("no license file in", p["name"])
        for f in pick: texts.setdefault(f.read_text().strip(), []).append(p["name"])
    out = "Bookstacker includes these Rust libraries:\n\n" + "\n".join(names) + "\n"
    for t, n in texts.items(): out += f"\n{'=' * 72}\n{', '.join(n)}\n{'=' * 72}\n\n{t}\n"
    (root / to).write_text(out)
