"""Helps the release workflow: checks the version and takes the release notes
from CHANGELOG.md.

    release.py check VERSION
    release.py notes VERSION
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent


def notes(version):
    found = []
    inside = False
    for line in (ROOT / "CHANGELOG.md").read_text(encoding="utf-8").splitlines():
        if line.startswith("## "):
            inside = line[3:].split()[:1] == [version]
        elif inside:
            found.append(line)
    text = "\n".join(found).strip()
    if not text:
        sys.exit(f"CHANGELOG.md has no section for {version}")
    return text


def check(version):
    notes(version)
    cargo_text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    cargo_match = re.search(r'^version\s*=\s*"([^"]+)"', cargo_text, re.M)
    if not cargo_match:
        sys.exit("Cargo.toml has no package version")
    versions = [("Cargo.toml", cargo_match.group(1))]

    plist_text = (ROOT / "packaging/Info.plist").read_text(encoding="utf-8")
    for key in ("CFBundleVersion", "CFBundleShortVersionString"):
        match = re.search(rf"<key>{key}</key>\s*<string>([^<]+)</string>", plist_text)
        if not match:
            sys.exit(f"packaging/Info.plist has no {key}")
        versions.append((f"packaging/Info.plist ({key})", match.group(1)))

    for where, found in versions:
        if found != version:
            sys.exit(f"The tag says {version}, but {where} says {found}")


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("check", "notes"):
        sys.exit(__doc__.strip())
    what, version = sys.argv[1], sys.argv[2]
    if what == "check":
        check(version)
    else:
        print(notes(version))
