#!/usr/bin/env python3
"""Writes THIRD-PARTY-NOTICES.txt: the licences of all code that is part of the plugin or its helper.

    scripts/third-party.py            writes it
    scripts/third-party.py --check    fails if it is not up to date
"""
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OWN = {"keycloak-dsp", "keycloak-hook", "keycloak-ipc", "keycloak-obs", "keycloak-sentinel"}
RUST = """Copyright (c) The Rust Project Developers

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def run(*command):
    return subprocess.run(command, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def built_in():
    """Names and versions of the crates that end up in the files, on any system. Macros only help to build them."""
    lines = run("cargo", "tree", "--workspace", "--locked", "--edges", "normal,no-proc-macro", "--target", "all",
                "--prefix", "none", "--format", "{p}").splitlines()
    crates = {tuple(line.split()[:2]) for line in lines if line.strip()}
    return sorted((name, version.lstrip("v")) for name, version in crates if name not in OWN)


def licence(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    for name in ("LICENSE-MIT", "license-mit", "LICENSE.txt", "LICENSE"):
        if (folder / name).is_file():
            text = (folder / name).read_text(encoding="utf-8")
            return "\n".join(line.strip() for line in text.strip().splitlines())
    sys.exit(f"{package['name']}: no licence that is known here")


def main():
    packages = {(p["name"], p["version"]): p
                for p in json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))["packages"]}
    texts = {}
    for crate in built_in():
        # The import libraries of Windows hold no code of their own, and share one licence with windows-targets.
        if re.match(r"windows_(aarch64|i686|x86_64)_", crate[0]):
            continue
        if "MIT" not in packages[crate]["license"]:
            sys.exit(f"{crate[0]}: {packages[crate]['license']} was not looked at yet")
        texts.setdefault(licence(packages[crate]), []).append(" ".join(crate))
    out = ["# Third-party software", "",
           "The plugin and its helper contain the following free software, used under the MIT licence. This file is",
           "written by `scripts/third-party.py`.", "", "## The standard library of Rust", "", "```text", RUST, "```"]
    for text, names in sorted(texts.items(), key=lambda t: t[1]):
        out += ["", "## " + ", ".join(names), "", "```text", text, "```"]
    new, file = "\n".join(out) + "\n", ROOT / "THIRD-PARTY-NOTICES.txt"
    if "--check" in sys.argv[1:]:
        if not file.is_file() or file.read_text(encoding="utf-8") != new:
            sys.exit("THIRD-PARTY-NOTICES.txt is not up to date: run scripts/third-party.py")
    else:
        file.write_text(new, encoding="utf-8")


main()
