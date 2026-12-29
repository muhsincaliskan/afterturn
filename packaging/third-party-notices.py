#!/usr/bin/env python3
"""Print the license notices of everything a release of Afterturn contains.

    python3 packaging/third-party-notices.py <rust-target>... > THIRD-PARTY-NOTICES.txt

Covers the Rust standard library, the crates linked into the binary for the
given targets, and the npm packages the dashboard is built from. Needs
`npm --prefix web ci` first. Fails when a package comes without a license text.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
LICENSE_FILE = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense)", re.I)
NOT_TEXT = {".rs", ".html", ".js", ".json", ".toml", ".py"}


def texts(folder: Path) -> list[str]:
    files = [
        file
        for file in folder.rglob("*")
        if len(file.relative_to(folder).parts) <= 2
        and "node_modules" not in file.relative_to(folder).parts
        and (LICENSE_FILE.match(file.name) or file.parent.name.upper() == "LICENSES")
        and file.is_file()
        and file.suffix not in NOT_TEXT
    ]
    return [file.read_text("utf-8", "replace").strip() for file in sorted(files)]


def crates(target: str) -> dict:
    """Crates linked into the binary: no build scripts, macros or test helpers."""
    data = json.loads(
        subprocess.check_output(
            ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target],
            cwd=ROOT,
        )
    )
    packages = {package["id"]: package for package in data["packages"]}
    nodes = {node["id"]: node for node in data["resolve"]["nodes"]}
    found, queue = {}, [data["resolve"]["root"]]
    while queue:
        for dep in nodes[queue.pop()]["deps"]:
            package = packages[dep["pkg"]]
            linked = any(kind["kind"] is None for kind in dep["dep_kinds"])
            macro = any("proc-macro" in part["kind"] for part in package["targets"])
            if linked and not macro and dep["pkg"] not in found:
                found[dep["pkg"]] = package
                queue.append(dep["pkg"])
    return found


def main() -> None:
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    entries = []

    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], cwd=ROOT, text=True).strip())
    standard = [
        (sysroot / "share/doc/rustfmt" / name).read_text("utf-8").strip()
        for name in ("LICENSE-APACHE", "LICENSE-MIT")
    ]
    entries.append(("Rust standard library", "MIT OR Apache-2.0", "The Rust Project Developers", "https://github.com/rust-lang/rust", standard))

    linked = {}
    for target in sys.argv[1:]:
        linked.update(crates(target))
    for package in linked.values():
        entries.append((
            f"{package['name']} {package['version']}",
            package["license"],
            ", ".join(re.sub(r"\s*<[^>]*>", "", author) for author in package["authors"]),
            f"https://crates.io/crates/{package['name']}/{package['version']}",
            texts(Path(package["manifest_path"]).parent),
        ))

    lock = json.loads((ROOT / "web/package-lock.json").read_text("utf-8"))
    for path, package in lock["packages"].items():
        if not path or package.get("dev") or package.get("optional"):
            continue
        name = path.split("node_modules/")[-1]
        manifest = json.loads((ROOT / "web" / path / "package.json").read_text("utf-8"))
        author = manifest.get("author") or ""
        if isinstance(author, dict):
            author = author.get("name", "")
        entries.append((
            f"{name} {package['version']} (npm)",
            package.get("license"),
            re.sub(r"\s*[<(].*", "", author),
            f"https://www.npmjs.com/package/{name}/v/{package['version']}",
            texts(ROOT / "web" / path),
        ))

    entries.sort(key=lambda entry: entry[0].lower())
    numbers: dict[str, int] = {}
    lines = [
        "Afterturn contains the software and the font listed here. Each entry names its",
        "license, its source and the numbers of its license texts, which follow the list.",
        "",
    ]
    for name, license, authors, url, found in entries:
        if not found:
            sys.exit(f"{name} has no license text")
        refs = [numbers.setdefault(text, len(numbers) + 1) for text in dict.fromkeys(found)]
        lines += [name, f"  License: {license or 'see the text'}"]
        if authors:
            lines.append(f"  Authors: {authors}")
        lines.append(f"  Source: {url}")
        lines += [f"  Texts: {', '.join(map(str, refs))}", ""]
    for text, number in numbers.items():
        lines += ["=" * 78, f"Text {number}", "=" * 78, "", text, ""]
    print("\n".join(lines))
    print(f"{len(entries)} packages, {len(numbers)} license texts", file=sys.stderr)


if __name__ == "__main__":
    main()
