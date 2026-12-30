#!/usr/bin/env python3
"""The licences of all that is in the app and in the thinkpol beside it, in one file.

    licences.py THINKPOL-VPN CARGOS-TARGET GOOS FILE
"""

import json, os, subprocess, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent


def says(*command, cwd=HERE, **env):
    return subprocess.run(command, cwd=cwd, env=os.environ | env, check=True, stdout=subprocess.PIPE, text=True).stdout


def texts(folder):
    names = ("licen", "copying", "notice")
    files = [f for f in sorted(Path(folder).iterdir()) if f.is_file() and f.name.lower().startswith(names)]
    return [f.read_text() for f in files]


def licences(vpn, target, goos, tags=""):
    """Whose, and their texts: (name, [text])."""
    yield "thinkpol", [(HERE / "LICENSE").read_text(), (vpn / "LICENSE").read_text()]
    crates = json.loads(says("cargo", "metadata", "--format-version", "1", "--filter-platform", target))["packages"]
    for crate in crates:
        if crate["source"]:
            yield f"{crate['name']} {crate['version']}, {crate['license']}", texts(Path(crate["manifest_path"]).parent)
    module = "{{with .Module}}{{if not .Main}}{{.Path}} {{.Version}}\t{{.Dir}}{{end}}{{end}}"
    go = says("go", "list", "-deps", "-tags", tags, "-f", module, "./cmd/thinkpol", cwd=vpn, GOOS=goos)
    for line in sorted(set(filter(None, go.splitlines()))):
        name, folder = line.split("\t")
        yield name, texts(folder)
    yield "Go", texts(says("go", "env", "GOROOT", cwd=vpn).strip())


def write(all, file):
    whose = {}
    for name, its in all:
        if not its:
            print(f"no licence text: {name}")
        whose.setdefault("\n\n".join(its).strip(), []).append(name)
    parts = ["\n".join(names) + "\n\n" + text for text, names in whose.items()]
    Path(file).write_text(("\n\n" + "=" * 78 + "\n\n").join(parts) + "\n")


if __name__ == "__main__":
    vpn, target, goos, file = sys.argv[1:]
    write(licences(Path(vpn).resolve(), target, goos), file)
