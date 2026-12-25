#!/usr/bin/env python3
"""Verify the AdiPlay-Native MSI and MSIX packages, on any OS.

    python packaging/verify-packages.py [dist/AdiPlay-Native.msi]
                                        [dist/AdiPlay-Native.msix]

With no arguments both packages are looked up in dist/. The checks are
structural: they prove the files are well-formed packages carrying the
right version, executable, and icons. They cannot prove Windows will
install them - that still needs one real install test on Windows (and,
for the MSIX, a signature: unsigned packages are for the Store only).

Exit code is non-zero if any check fails.
"""
import base64
import hashlib
import re
import struct
import sys
import zipfile
from pathlib import Path
from xml.etree import ElementTree

ROOT = Path(__file__).resolve().parents[1]
FAILURES = []


def check(label: str, ok: bool, detail: str = "") -> None:
    print(f"  {'PASS' if ok else 'FAIL'}  {label}" + (f" - {detail}" if detail else ""))
    if not ok:
        FAILURES.append(label)


def cargo_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    return re.search(r'(?ms)^\[package\].*?^version\s*=\s*"([^"]+)"', text).group(1)


def png_size(data: bytes):
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        return None
    return struct.unpack(">II", data[16:24])


def verify_msix(path: Path, version: str) -> None:
    print(f"MSIX: {path}")
    if not path.is_file():
        check("package exists", False, "not found")
        return
    check("package exists", True, f"{path.stat().st_size} bytes")
    try:
        package = zipfile.ZipFile(path)
    except zipfile.BadZipFile:
        check("OPC/zip container readable", False)
        return
    names = package.namelist()
    check("OPC/zip container readable", True, f"{len(names)} entries")
    check("no duplicate entries", len(names) == len(set(names)))
    for required in ("AppxManifest.xml", "AppxBlockMap.xml",
                     "[Content_Types].xml", "AdiPlay-Native.exe"):
        check(f"contains {required}", required in names)
    signed = "AppxSignature.p7x" in names
    print(f"  INFO  signature: {'present (sideloadable if trusted)' if signed else 'unsigned (Store submission / sign before sideload)'}")

    exe = package.read("AdiPlay-Native.exe")
    pe_offset = struct.unpack("<I", exe[0x3C:0x40])[0] if len(exe) > 0x40 else 0
    machine = (struct.unpack("<H", exe[pe_offset + 4:pe_offset + 6])[0]
               if exe[pe_offset:pe_offset + 4] == b"PE\0\0" else 0)
    check("payload is a Windows x64 PE executable",
          exe[:2] == b"MZ" and machine == 0x8664,
          f"{len(exe)} bytes, machine=0x{machine:04x}")
    # The app icon is embedded in the EXE resource section; the ICO source
    # carries 16..256 px PNG frames, so look for a PNG frame inside the PE.
    check("executable carries an embedded icon (.rsrc PNG frame)",
          b"\x89PNG\r\n\x1a\n" in exe)

    manifest = ElementTree.fromstring(package.read("AppxManifest.xml"))
    ns = {"m": "http://schemas.microsoft.com/appx/manifest/foundation/windows10",
          "uap": "http://schemas.microsoft.com/appx/manifest/uap/windows10",
          "rescap": "http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"}
    identity = manifest.find("m:Identity", ns)
    check("manifest identity version is Cargo version + .0",
          identity.get("Version") == f"{version}.0",
          f"Identity Version={identity.get('Version')}, Cargo={version}")
    check("manifest architecture is x64",
          identity.get("ProcessorArchitecture") == "x64")
    print(f"  INFO  Identity Name={identity.get('Name')!r} "
          f"Publisher={identity.get('Publisher')!r} "
          "(placeholders until Partner Center values are used)")
    app = manifest.find("m:Applications/m:Application", ns)
    check("application entry point is full-trust desktop bridge",
          app.get("EntryPoint") == "Windows.FullTrustApplication"
          and app.get("Executable") == "AdiPlay-Native.exe")
    caps = {c.get("Name") for c in manifest.findall(".//m:Capability", ns)}
    caps |= {c.get("Name") for c in manifest.findall(".//rescap:Capability", ns)}
    check("capabilities include internetClient + runFullTrust",
          {"internetClient", "runFullTrust"} <= caps, ", ".join(sorted(caps)))

    # Every logo the manifest references must exist at its declared size.
    visual = app.find("uap:VisualElements", ns)
    tile = visual.find("uap:DefaultTile", ns)
    logo_refs = {
        "Assets/StoreLogo.png": (50, 50),
        visual.get("Square44x44Logo").replace("\\", "/"): (44, 44),
        visual.get("Square150x150Logo").replace("\\", "/"): (150, 150),
        tile.get("Square71x71Logo").replace("\\", "/"): (71, 71),
        tile.get("Wide310x150Logo").replace("\\", "/"): (310, 150),
        tile.get("Square310x310Logo").replace("\\", "/"): (310, 310),
    }
    for name, size in logo_refs.items():
        actual = png_size(package.read(name)) if name in names else None
        check(f"logo {name} is {size[0]}x{size[1]}", actual == size,
              f"found {actual}")
    scales = [n for n in names if ".scale-" in n or ".targetsize-" in n]
    check("scaled/target-size logo variants included", len(scales) >= 30,
          f"{len(scales)} variants")

    # Recompute the block map: every listed file, every 64 KiB block.
    blockmap = ElementTree.fromstring(package.read("AppxBlockMap.xml"))
    bns = {"b": "http://schemas.microsoft.com/appx/2010/blockmap"}
    listed = {}
    for entry in blockmap.findall("b:File", bns):
        listed[entry.get("Name")] = (
            int(entry.get("Size")),
            [b.get("Hash") for b in entry.findall("b:Block", bns)],
            int(entry.get("LfhSize")))
    payload = [n for n in names
               if n not in ("[Content_Types].xml", "AppxBlockMap.xml",
                            "AppxSignature.p7x")]
    check("block map lists every payload file",
          set(listed) == set(payload),
          f"{len(listed)} listed, {len(payload)} in package")
    bad = []
    raw = path.read_bytes()
    lfh_bad = []
    for info in package.infolist():
        if info.filename not in listed:
            continue
        name_len, extra_len = struct.unpack(
            "<HH", raw[info.header_offset + 26:info.header_offset + 30])
        if listed[info.filename][2] != 30 + name_len + extra_len:
            lfh_bad.append(info.filename)
    check("block map local-header sizes match the container", not lfh_bad,
          ", ".join(lfh_bad) if lfh_bad else "all LfhSize values verified")
    for name, (size, hashes, _lfh) in listed.items():
        data = package.read(name)
        expect = [base64.b64encode(
            hashlib.sha256(data[i:i + 65536]).digest()).decode()
            for i in range(0, max(len(data), 1), 65536)]
        if size != len(data) or hashes != expect:
            bad.append(name)
    check("block map hashes match file contents", not bad,
          ", ".join(bad) if bad else "all SHA-256 block hashes verified")


def verify_msi(path: Path, version: str) -> None:
    print(f"MSI: {path}")
    if not path.is_file():
        check("package exists", False, "not found")
        return
    data = path.read_bytes()
    check("package exists", True, f"{len(data)} bytes")
    # MSI files are OLE Compound File Binary containers.
    check("OLE compound-file container (MSI)",
          data[:8] == bytes.fromhex("D0CF11E0A1B11AE1"))
    # Summary Information / table strings are stored UTF-16LE. These checks
    # prove the product name, version, and payload file name were baked in.
    for label, needle in (
            ("product name AdiPlay-Native", "AdiPlay-Native"),
            (f"product version {version}", version),
            ("payload AdiPlay-Native.exe", "AdiPlay-Native.exe"),
            ("publisher AdiPlay", "AdiPlay")):
        check(f"contains {label}",
              needle.encode("utf-16le") in data or needle.encode() in data)
    wxs = (ROOT / "packaging" / "wix" / "AdiPlay.wxs").read_text(encoding="utf-8")
    upgrade = re.search(r'UpgradeCode="([0-9A-Fa-f-]{36})"', wxs)
    check("WiX source pins a stable UpgradeCode", bool(upgrade),
          upgrade.group(1) if upgrade else "missing")
    check("WiX source installs per-user with major-upgrade rules",
          'Scope="perUser"' in wxs and "<MajorUpgrade" in wxs)
    wxs_v3 = (ROOT / "packaging" / "wix" / "AdiPlay.v3.wxs").read_text(
        encoding="utf-8")
    guids = lambda text: set(re.findall(
        r"(?:UpgradeCode|Guid)=\"([0-9A-Fa-f-]{36})\"", text))
    check("WiX v5 and v3 sources share UpgradeCode + component GUIDs",
          guids(wxs) == guids(wxs_v3) and len(guids(wxs)) == 4,
          f"{len(guids(wxs))} GUIDs in each")
    ico = (ROOT / "assets" / "icon.ico").read_bytes()
    count = struct.unpack("<H", ico[4:6])[0]
    check("installer icon source has 16-256 px frames", count >= 6,
          f"{count} frames in assets/icon.ico")
    print("  INFO  signature: check on Windows with "
          "Get-AuthenticodeSignature (unsigned until a code-signing "
          "certificate is configured)")


def main() -> None:
    version = cargo_version()
    args = [Path(a) for a in sys.argv[1:]]
    msi = next((a for a in args if a.suffix == ".msi"),
               None if args else ROOT / "dist" / "AdiPlay-Native.msi")
    msix = next((a for a in args if a.suffix == ".msix"),
                None if args else ROOT / "dist" / "AdiPlay-Native.msix")
    print(f"AdiPlay-Native {version} package verification\n")
    if msi is not None:
        verify_msi(msi, version)
        print()
    if msix is not None:
        verify_msix(msix, version)
    print()
    if FAILURES:
        print(f"{len(FAILURES)} check(s) FAILED: {', '.join(FAILURES)}")
        sys.exit(1)
    print("All package checks passed.")


if __name__ == "__main__":
    main()
