#!/usr/bin/env python3
"""Check that every phrase the Mac app shows is translated, after `swift build`.

The compiler itself says which phrases there are, with their placeholders, so this finds
what a search of the source would miss."""

import json
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory

PACKAGE = Path(__file__).resolve().parents[1] / "platforms" / "darwin"
MODULES = ["YondaViewerKit", "YondaHostUI", "Yonda"]
PLACEHOLDER = re.compile(r"%(?:\d+\$)?(@|l*[dfu])")


def said(*command):
    return subprocess.run(command, cwd=PACKAGE, check=True, capture_output=True, text=True).stdout.strip()


def start(module, built, sdk, out):
    """One compiler for each module; they do not wait for each other."""
    (out / module).mkdir()
    sources = sorted(str(path) for path in (PACKAGE / "Sources/macOS" / module).rglob("*.swift"))
    command = ["xcrun", "swiftc", "-c", "-Onone", "-wmo", "-swift-version", "5", "-package-name", "darwin"]
    command += ["-suppress-warnings", "-sdk", sdk, "-target", "arm64-apple-macos26.0", "-module-name", module]
    command += ["-I", built, "-I", f"{built}/include", "-o", str(out / f"{module}.o")]
    command += ["-emit-localized-strings", "-emit-localized-strings-path", str(out / module), *sources]
    return subprocess.Popen(command, cwd=PACKAGE, stderr=subprocess.PIPE, text=True)


def phrases():
    built, sdk = said("swift", "build", "--show-bin-path"), said("xcrun", "--sdk", "macosx", "--show-sdk-path")
    with TemporaryDirectory() as directory:
        out = Path(directory)
        for module, compiler in [(module, start(module, built, sdk, out)) for module in MODULES]:
            problems = compiler.communicate()[1]
            if compiler.returncode:
                sys.exit(f"{module} does not compile. Run `swift build` in {PACKAGE} first.\n{problems}")
        for file in out.rglob("*.stringsdata"):
            for items in json.loads(file.read_text()).get("tables", {}).values():
                yield from (item["key"] for item in items)


def main():
    # What is only placeholders and signs reads the same in every language.
    shown = {phrase for phrase in phrases() if re.search(r"[A-Za-z]", PLACEHOLDER.sub("", phrase))}
    problems = []
    for file in sorted(PACKAGE.glob("Localization/*.lproj/Localizable.strings")):
        translated = json.loads(said("plutil", "-convert", "json", "-o", "-", str(file)))
        name = file.parent.stem
        problems += [f"{name}: not translated: {phrase}" for phrase in sorted(shown - translated.keys())]
        problems += [f"{name}: said no more: {phrase}" for phrase in sorted(translated.keys() - shown)]
        for phrase, translation in translated.items():
            if sorted(PLACEHOLDER.findall(phrase)) != sorted(PLACEHOLDER.findall(translation)):
                problems.append(f"{name}: other placeholders than in the source: {phrase}")
    if problems:
        sys.exit("\n".join(problems))
    print(f"{len(shown)} phrases, all translated")


if __name__ == "__main__":
    main()
