#!/usr/bin/env python3
"""Build dist/AdiPlay-Native.msi on Linux with wixl (msitools).

The WiX v4/v5 tool only runs on Windows, so on Linux the MSI is built
from the WiX v3-schema source (packaging/wix/AdiPlay.v3.wxs) with wixl.
Both sources describe the same product (same UpgradeCode and component
GUIDs) and their MSIs upgrade each other in place; the only difference
is the license wizard, which wixl cannot build.

    python packaging/build-msi.py [--exe dist/AdiPlay-Native.exe]
                                  [--out dist/AdiPlay-Native.msi]

Install wixl with your package manager, for example:
    sudo apt install wixl        # Debian/Ubuntu (msitools)
On Windows use packaging/build-msi.ps1 (WiX 5) instead.
"""
import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def cargo_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'(?ms)^\[package\].*?^version\s*=\s*"([^"]+)"', text)
    if not match:
        sys.exit("Could not read the package version from Cargo.toml")
    return match.group(1)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--exe", default=str(ROOT / "dist" / "AdiPlay-Native.exe"))
    parser.add_argument("--out", default=str(ROOT / "dist" / "AdiPlay-Native.msi"))
    args = parser.parse_args()

    exe = Path(args.exe)
    if not exe.is_file():
        sys.exit(f"Executable not found: {exe} (build it first, or pass --exe)")
    wixl = shutil.which("wixl")
    if not wixl:
        sys.exit("wixl not found. Install msitools (for example: "
                 "sudo apt install wixl), or build on Windows with "
                 "packaging/build-msi.ps1.")

    version = cargo_version()
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    # wixl resolves SourceFile paths relative to the working directory
    # and rejects absolute ones, so pass everything relative to ROOT.
    def rel(path: Path) -> str:
        return os.path.relpath(path, ROOT)

    command = [
        wixl, "-a", "x64",
        "-D", f"Version={version}",
        "-D", f"ExePath={rel(exe.resolve())}",
        "-D", f"IconPath={rel(ROOT / 'assets' / 'icon.ico')}",
        "-o", rel(out.resolve()),
        rel(ROOT / "packaging" / "wix" / "AdiPlay.v3.wxs"),
    ]
    print("+", " ".join(command))
    result = subprocess.run(command, cwd=ROOT)
    if result.returncode != 0:
        sys.exit(f"wixl failed with exit code {result.returncode}")
    print(f"Built {out} ({out.stat().st_size} bytes, version {version}, "
          "per-user MSI, no license wizard - see docs/PACKAGING.md)")


if __name__ == "__main__":
    main()
