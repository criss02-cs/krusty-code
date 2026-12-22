"""Le note di una versione e `latest.json`, che l'editor scarica per sapere se ce n'è una nuova.

    python packaging/release/manifest.py notes 0.4.0
    python packaging/release/manifest.py latest 0.4.0 dist

`notes` scrive la sezione di CHANGELOG.md (errore se manca); `latest` mette `latest.json` accanto
ai pacchetti `KrustyCode-v<versione>-<nome>.<estensione>`. Lo legge `crates/update/src/manifest.rs`:
le versioni già installate conoscono questo formato, quindi si può solo aggiungere.
"""

import hashlib
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

REPOSITORY = "https://github.com/criss02-cs/krusty-code"
CHANGELOG = Path(__file__).parents[2] / "CHANGELOG.md"
# Se ne manca uno la release non è completa. Il primo è quello che l'editor si installa da solo.
PACKAGES = [
    "windows-x64-setup.exe",
    "windows-x64.zip",
    "macos-arm64.dmg",
    "macos-arm64.zip",
    "macos-x86_64.dmg",
    "macos-x86_64.zip",
]


def notes(version):
    text = CHANGELOG.read_text(encoding="utf-8")
    sections = re.split(r"^## ", text, flags=re.MULTILINE)[1:]
    for section in sections:
        title, _, body = section.partition("\n")
        if title.split()[0] == version and body.strip():
            return body.strip() + "\n"
    sys.exit(f"CHANGELOG.md non ha una sezione «## {version}»")


def latest(version, dist):
    packages = {}
    for name in PACKAGES:
        file = f"KrustyCode-v{version}-{name}"
        data = (dist / file).read_bytes()
        packages[name] = {
            "url": f"{REPOSITORY}/releases/download/v{version}/{file}",
            "sha256": hashlib.sha256(data).hexdigest(),
            "size": len(data),
        }
    manifest = {
        "version": version,
        "date": datetime.now(timezone.utc).strftime("%Y-%m-%d"),
        "notes": notes(version),
        "packages": packages,
    }
    text = json.dumps(manifest, ensure_ascii=False, indent=2) + "\n"
    (dist / "latest.json").write_text(text, encoding="utf-8", newline="\n")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["notes", version]:
            sys.stdout.reconfigure(encoding="utf-8")
            sys.stdout.write(notes(version))
        case ["latest", version, dist]:
            latest(version, Path(dist))
        case _:
            sys.exit(__doc__)
