"""Add license files beside the products, after signing and before checksums."""

import json
from pathlib import Path
import re
import subprocess
import sys
from zipfile import ZIP_DEFLATED, ZipFile


def run(*args):
    return subprocess.check_output(args, text=True).strip()


def packages():
    """Resolve the native product trees without pulling in the whole build toolchain."""
    host = re.search(r"^host: (\S+)", run("rustc", "-vV"), re.MULTILINE).group(1)
    metadata = json.loads(run("cargo", "metadata", "--locked", "--offline",
                              "--format-version", "1", "--filter-platform", host))
    registry = {(p["name"], p["version"]): p for p in metadata["packages"] if p["source"]}
    tree = run("cargo", "tree", "--locked", "--offline", "--target", host,
               "-p", "yonda-cli", "-p", "yonda-ffi", "--edges", "normal",
               "--prefix", "none", "--format", "{p}")
    selected = set()
    workspace = {p["name"] for p in metadata["packages"] if p["id"] in metadata["workspace_members"]}
    for line in tree.splitlines():
        if not line.strip():
            continue
        name, version, *_ = line.split()
        if name not in workspace:
            selected.add((name, version.removeprefix("v")))
    # The Swift templates also contribute code to the generated bindings.
    selected.update(k for k in registry if k[0] == "uniffi_bindgen")
    return [registry[k] for k in sorted(selected)]


def third_party():
    lines = [
        "Yonda third-party notices",
        "",
        "This inventory covers the macOS CLI and app packages together. It includes",
        "procedural macros and the UniFFI Swift template generator. Individual",
        "products use subsets of these dependencies. Numbered texts follow the index.",
        "",
        "UniFFI components are available under the Mozilla Public License 2.0.",
        "The Source entries below link to the corresponding source archives.",
        "License terms: https://www.mozilla.org/MPL/2.0/",
    ]
    texts = {}
    for package in packages():
        name, version, license_id = (package[k] for k in ("name", "version", "license"))
        if not license_id or package["source"] != "registry+https://github.com/rust-lang/crates.io-index":
            raise SystemExit(f"Review source and license for {name} {version}")
        root = Path(package["manifest_path"]).parent
        files = sorted(f for f in root.rglob("*") if f.is_file() and
                       re.match(r"(licen[sc]e|copying|copyright|notice|unlicense)", f.name, re.I))
        if not files and not (name.startswith("uniffi") and license_id == "MPL-2.0"):
            raise SystemExit(f"No license text found for {name} {version}")
        lines.extend(["", f"{name} {version}    {license_id}",
                      f"  Source: https://static.crates.io/crates/{name}/{name}-{version}.crate"])
        for path in files:
            text = path.read_text(encoding="utf-8").strip()
            if not text:
                raise SystemExit(f"Empty license for {name}")
            number = texts.setdefault(text, len(texts) + 1)
            lines.append(f"  [{number:03}] {path.relative_to(root)}")
    for text, number in texts.items():
        lines.extend(["", "=" * 72, f"[{number:03}]", "", text])
    return ("\n".join(lines) + "\n").encode()


def main(directory, tag):
    rust = Path(run("rustc", "--print", "sysroot")) / "share/doc/rust/COPYRIGHT-library.html"
    if not rust.is_file():
        raise SystemExit("Install Rust library notices with 'rustup component add rust-docs'.")
    files = {
        "LICENSE-MIT": Path("LICENSE-MIT").read_bytes(),
        "LICENSE-APACHE": Path("LICENSE-APACHE").read_bytes(),
        "THIRD-PARTY.txt": third_party(),
        "Rust-library.html": rust.read_bytes(),
    }
    for product in ("Yonda", "YondaViewer", "YondaHost", "yonda-cli"):
        path = Path(directory) / f"{product}-{tag}.zip"
        entries = {f"{product}-Licenses/{name}": data for name, data in files.items()}
        with ZipFile(path, "r") as archive:
            original = {name: archive.read(name) for name in archive.namelist()}
            if original.keys() & entries.keys():
                raise SystemExit(f"Duplicate license entries in {path}")
        with ZipFile(path, "a", compression=ZIP_DEFLATED) as archive:
            for name, data in entries.items():
                archive.writestr(name, data)
        with ZipFile(path, "r") as archive:
            if {name: archive.read(name) for name in archive.namelist()} != {**original, **entries}:
                raise SystemExit(f"Archive verification failed for {path}")


if __name__ == "__main__":
    main(*sys.argv[1:])
