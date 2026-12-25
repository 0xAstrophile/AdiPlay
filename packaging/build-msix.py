#!/usr/bin/env python3
"""Build an unsigned AdiPlay-Native .msix without the Windows SDK.

An MSIX package is an OPC (zip) container: AppxManifest.xml, the payload
files, [Content_Types].xml, and AppxBlockMap.xml (a SHA-256 hash of every
64 KiB block of every file). This script assembles exactly that, so the
package can be produced and inspected on Linux/macOS as well as Windows:

    python packaging/build-msix.py [--exe dist/AdiPlay-Native.exe]
                                   [--out dist/AdiPlay-Native.msix]
                                   [--identity-name NAME]
                                   [--publisher "CN=..."]
                                   [--publisher-display-name NAME]

The version is read from Cargo.toml and written as X.Y.Z.0 (the fourth
part is reserved by the Microsoft Store and must be 0).

The result is UNSIGNED on purpose:
* Microsoft Store submission: upload it as-is (with the Partner Center
  identity values passed via the flags above); Microsoft signs it after
  certification. Never self-sign a Store submission.
* Sideloading: sign it first with signtool and a certificate whose
  subject matches the manifest Publisher, and trust that certificate on
  the target machine. packaging/build-msix.ps1 does the Windows-native
  build (makeappx + optional signtool) when the Windows SDK is present.
"""
import argparse
import base64
import hashlib
import re
import sys
import zipfile
from pathlib import Path
from xml.sax.saxutils import escape

ROOT = Path(__file__).resolve().parents[1]
MSIX_DIR = ROOT / "packaging" / "msix"
BLOCK = 65536

CONTENT_TYPES = {
    "exe": "application/x-msdownload",
    "png": "image/png",
    "xml": "application/xml",
    "txt": "text/plain",
    "md": "text/markdown",
    "json": "application/json",
    "dll": "application/x-msdownload",
    "ico": "image/x-icon",
}


def cargo_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'(?ms)^\[package\].*?^version\s*=\s*"([^"]+)"', text)
    if not match:
        sys.exit("Could not read the package version from Cargo.toml")
    return match.group(1)


def render_manifest(version: str, identity: str, publisher: str,
                    publisher_display: str) -> bytes:
    text = (MSIX_DIR / "AppxManifest.xml").read_text(encoding="utf-8")
    # Drop the maintainer comment; the shipped manifest stays clean.
    text = re.sub(r"<!--.*?-->", "", text, flags=re.S)
    text = re.sub(r'(<Identity[^>]*\bName=")[^"]*(")',
                  lambda m: m.group(1) + escape(identity, {'"': "&quot;"}) + m.group(2),
                  text, count=1)
    text = re.sub(r'(<Identity[^>]*\bPublisher=")[^"]*(")',
                  lambda m: m.group(1) + escape(publisher, {'"': "&quot;"}) + m.group(2),
                  text, count=1)
    text = re.sub(r'(<Identity[^>]*\bVersion=")[^"]*(")',
                  lambda m: m.group(1) + f"{version}.0" + m.group(2),
                  text, count=1)
    text = re.sub(r"(<PublisherDisplayName>)[^<]*(</PublisherDisplayName>)",
                  lambda m: m.group(1) + escape(publisher_display) + m.group(2),
                  text, count=1)
    return text.encode("utf-8")


def block_map(files: dict) -> bytes:
    lines = [
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>',
        '<BlockMap xmlns="http://schemas.microsoft.com/appx/2010/blockmap"'
        ' HashMethod="http://www.w3.org/2001/04/xmlenc#sha256">',
    ]
    for name in sorted(files):
        data = files[name]
        # Local file header size in the zip container this script writes:
        # 30 fixed bytes + file name, no extra field. Windows uses it to
        # locate each file's data when streaming the package.
        lfh_size = 30 + len(name.encode("utf-8"))
        lines.append(
            f'  <File Name="{escape(name, {chr(34): "&quot;"})}"'
            f' Size="{len(data)}" LfhSize="{lfh_size}">')
        for offset in range(0, max(len(data), 1), BLOCK):
            chunk = data[offset:offset + BLOCK]
            digest = base64.b64encode(hashlib.sha256(chunk).digest()).decode()
            lines.append(f'    <Block Hash="{digest}" />')
        lines.append("  </File>")
    lines.append("</BlockMap>")
    return ("\n".join(lines) + "\n").encode("utf-8")


def content_types(files: dict) -> bytes:
    extensions = sorted({Path(name).suffix.lstrip(".").lower()
                           for name in files} | {"xml"})
    lines = [
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>',
        '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">',
    ]
    for ext in extensions:
        mime = CONTENT_TYPES.get(ext, "application/octet-stream")
        lines.append(f'  <Default Extension="{ext}" ContentType="{mime}" />')
    lines.append("</Types>")
    return ("\n".join(lines) + "\n").encode("utf-8")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--exe", default=str(ROOT / "dist" / "AdiPlay-Native.exe"))
    parser.add_argument("--out", default=str(ROOT / "dist" / "AdiPlay-Native.msix"))
    parser.add_argument("--identity-name", default="AdiPlay",
                        help="Partner Center Identity Name (Store builds)")
    parser.add_argument("--publisher", default="CN=AdiPlay",
                        help="Partner Center Identity Publisher (Store builds)")
    parser.add_argument("--publisher-display-name", default="AdiPlay")
    args = parser.parse_args()

    exe = Path(args.exe)
    if not exe.is_file():
        sys.exit(f"Executable not found: {exe} (build it first, or pass --exe)")
    version = cargo_version()

    files = {
        "AdiPlay-Native.exe": exe.read_bytes(),
        "AppxManifest.xml": render_manifest(
            version, args.identity_name, args.publisher,
            args.publisher_display_name),
    }
    for asset in sorted((MSIX_DIR / "Assets").glob("*.png")):
        files[f"Assets/{asset.name}"] = asset.read_bytes()
    # Block map covers every payload file; [Content_Types].xml is the one
    # OPC part that is never listed in it.
    files["AppxBlockMap.xml"] = block_map(files)
    files["[Content_Types].xml"] = content_types(files)

    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as package:
        for name in sorted(files):
            info = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            package.writestr(info, files[name])
    print(f"Wrote {out} ({out.stat().st_size} bytes, "
          f"version {version}.0, {len(files)} files, unsigned)")


if __name__ == "__main__":
    main()
