#!/usr/bin/env python3
"""Fetch the pinned ONNX Runtime shared library beside a built CLI executable.

Every release asset ships the ONNX Runtime library next to the executable:
the Rust runtime loads it dynamically (ort load-dynamic). Archives are pinned
by SHA-256 in package.json and extracted member-validated, mirroring the
tool4d download discipline.
"""
import argparse
import hashlib
import json
import shutil
import stat
import tarfile
import tempfile
import urllib.parse
import urllib.request
import zipfile
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[1]
ALLOWED_HOST_SUFFIXES = ("github.com", "githubusercontent.com")


def pin(root, target):
    manifest = json.loads((Path(root) / "package.json").read_text(encoding="utf-8"))
    runtime = manifest.get("onnxruntime")
    if not isinstance(runtime, dict):
        raise ValueError("package.json has no onnxruntime pin block")
    key = "macos-universal" if target.startswith("macos-") else target
    entry = runtime.get(key)
    if not isinstance(entry, dict):
        raise ValueError("no pinned ONNX Runtime archive for target: " + target)
    for field in ("url", "sha256", "member", "file"):
        if not isinstance(entry.get(field), str) or not entry[field]:
            raise ValueError("incomplete ONNX Runtime pin for target: " + target)
    parsed = urllib.parse.urlparse(entry["url"])
    if parsed.scheme != "https" or parsed.port is not None or parsed.username or parsed.password:
        raise ValueError("ONNX Runtime pin must be a plain HTTPS URL")
    if not any(parsed.hostname == h or parsed.hostname.endswith("." + h)
               for h in ALLOWED_HOST_SUFFIXES):
        raise ValueError("ONNX Runtime pin host is not allowed: " + str(parsed.hostname))
    if len(entry["sha256"]) != 64:
        raise ValueError("ONNX Runtime pin sha256 must be hex SHA-256")
    return entry


def download(entry, cache):
    cache.mkdir(parents=True, exist_ok=True)
    if any(path.is_symlink() for path in (cache, *cache.parents)):
        raise ValueError("ONNX Runtime cache must not traverse symlinks")
    archive = cache / Path(urllib.parse.urlparse(entry["url"]).path).name
    if archive.is_file():
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        if digest == entry["sha256"]:
            return archive
        archive.unlink()
    request = urllib.request.Request(entry["url"], headers={"User-Agent": "moss-tts-release"})
    with urllib.request.urlopen(request, timeout=120) as response:
        final = urllib.parse.urlparse(response.geturl())
        if final.scheme != "https" or final.port is not None or final.username or final.password:
            raise ValueError("ONNX Runtime download redirect is not plain HTTPS")
        if not any(final.hostname == h or final.hostname.endswith("." + h)
                   for h in ALLOWED_HOST_SUFFIXES):
            raise ValueError("ONNX Runtime download redirect host is not allowed: " + str(final.hostname))
        data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != entry["sha256"]:
        raise ValueError("ONNX Runtime archive SHA-256 mismatch: " + digest)
    temporary = archive.with_name(archive.name + ".part")
    temporary.write_bytes(data)
    temporary.replace(archive)
    return archive


def member_bytes(archive, member):
    """Return the exact pinned member's bytes from a tar.gz or zip archive."""
    posix = PurePosixPath(member)
    if posix.is_absolute() or ".." in posix.parts:
        raise ValueError("pinned ONNX Runtime member must be a safe relative path")
    if archive.name.endswith(".zip"):
        with zipfile.ZipFile(archive) as packed:
            info = packed.getinfo(member.replace("./", ""))
            if info.is_dir():
                raise ValueError("pinned ONNX Runtime member is a directory")
            return packed.read(member.replace("./", ""))
    with tarfile.open(archive, "r:gz") as packed:
        for candidate in (member, "./" + member):
            found = packed.getmember(candidate) if candidate in packed.getnames() else None
            if found is not None:
                break
        if found is None or not found.isfile():
            raise ValueError("pinned ONNX Runtime member is missing or not a regular file")
        with tempfile.TemporaryDirectory() as scratch:
            packed.extract(found, scratch, filter="data")
            extracted = Path(scratch) / found.name
            return extracted.read_bytes()


def place(root, target):
    root = Path(root).resolve()
    entry = pin(root, target)
    archive = download(entry, root / ".tools" / "ort")
    data = member_bytes(archive, entry["member"])
    destination = root / "build" / target / entry["file"]
    if any(path.is_symlink() for path in (destination, *destination.parents)):
        raise ValueError("ONNX Runtime destination must not traverse symlinks")
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.write_bytes(data)
    destination.chmod(0o755)
    return destination


def verify(root, target):
    root = Path(root).resolve()
    entry = pin(root, target)
    destination = root / "build" / target / entry["file"]
    if (not destination.is_file() or destination.is_symlink()
            or any(path.is_symlink() for path in destination.parents)):
        raise ValueError("ONNX Runtime library is missing beside the executable: " + str(destination))
    archive = download(entry, root / ".tools" / "ort")
    expected = hashlib.sha256(member_bytes(archive, entry["member"])).hexdigest()
    actual = hashlib.sha256(destination.read_bytes()).hexdigest()
    if actual != expected:
        raise ValueError("ONNX Runtime library does not match the pinned member")
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("command", choices=("place", "verify"))
    parser.add_argument("--target", required=True,
                        help="macos-x64, macos-arm64, windows-x64 or windows-arm64")
    args = parser.parse_args()
    result = place(args.root, args.target) if args.command == "place" else verify(args.root, args.target)
    print(json.dumps({"target": args.target, "file": str(result),
                      "sha256": hashlib.sha256(result.read_bytes()).hexdigest()}))


if __name__ == "__main__":
    main()
