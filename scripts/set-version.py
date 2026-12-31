#!/usr/bin/env python3
"""Set the workspace version in Cargo.toml (the single source of truth for the app,
CLI and installers). Usage: python3 scripts/set-version.py 1.2.3"""

import os
import re
import sys

if len(sys.argv) != 2 or not re.fullmatch(r"\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?", sys.argv[1]):
    sys.exit("usage: set-version.py X.Y.Z")
path = os.path.join(os.path.dirname(__file__), "..", "Cargo.toml")
text = open(path, encoding="utf-8").read()
new, n = re.subn(r'(\[workspace\.package\][^\[]*?\nversion = )"[^"]+"', rf'\g<1>"{sys.argv[1]}"', text, count=1)
if n != 1:
    sys.exit("could not find [workspace.package] version in Cargo.toml")
open(path, "w", encoding="utf-8", newline="\n").write(new)
print(f"Cargo.toml version -> {sys.argv[1]}")
