#!/usr/bin/env python3
"""Assemble the standalone CLI release assets from verified native builds.

Produces, from one source revision and its native build manifests:

- moss-tts-cli-macos-universal.zip   universal macOS executable + ONNX Runtime
- moss-tts-cli-windows-x64.zip       Windows x64 executable + ONNX Runtime
- moss-tts-cli-windows-arm.zip       Windows ARM64 executable + ONNX Runtime

Staging itself never touches credentials. When Apple signing is required by
release-policy.json, sign_release.py calls sign_staged_zip() inside its gated,
secrets-bearing flow to Developer-ID sign the universal executable and the
ONNX Runtime dylib, notarize the final ZIP and verify the ticket. Windows
executables arrive already finalized by the Windows signing stages; this
module never re-signs them.
"""
import argparse
import hashlib
import json
import os
import shutil
import subprocess
import zipfile
from datetime import datetime, timezone
from pathlib import Path

from build_provenance import commit, sha256, verify
from ci_config import CLI_TARGETS, load_config
from ort_runtime import verify as verify_ort

def asset_names(cli):
    """Exact release asset names for the configured CLI basename.

    For the moss-tts CLI this yields the mandated release names:
    moss-tts-cli-macos-universal.zip, moss-tts-cli-windows-x64.zip and
    moss-tts-cli-windows-arm.zip.
    """
    return {
        "macos-universal": cli + "-cli-macos-universal.zip",
        "windows-x64": cli + "-cli-windows-x64.zip",
        "windows-arm": cli + "-cli-windows-arm.zip",
    }


def sign_staged_zip(root, commands, keychain_path, identity, secrets, scratch):
    """Re-sign and notarize the staged macOS CLI ZIP inside the gated signer.

    Called by sign_release.py while its temporary keychain is open; this module
    itself never touches Apple credentials.
    """
    from sign_release import (XCRUN, SigningError, notary_credentials, redact,
                              signature, sign_file, submission_uuid)
    root = Path(root).resolve()
    config = load_config(root, initialized=True)
    names = asset_names(config["cli"])
    staged = root / "build" / "cli-release" / names["macos-universal"]
    if not staged.is_file() or staged.is_symlink():
        raise SigningError("staged CLI release assets are required before Apple signing")
    work = scratch / "cli-assets"
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)
    with zipfile.ZipFile(staged) as packed:
        members = packed.namelist()
        if sorted(members) != sorted([config["cli"], "libonnxruntime.1.23.2.dylib"]):
            raise SigningError("staged macOS CLI ZIP has unexpected contents")
        for name in members:
            target = work / name
            target.write_bytes(packed.read(name))
            target.chmod(0o755)
    for path in (work / config["cli"], work / "libonnxruntime.1.23.2.dylib"):
        sign_file(commands, path, identity, keychain_path, "com.miyako.moss-tts")
        signature(commands, path, secrets["NOTARYTOOL_TEAM_ID"])
    signed_zip = scratch / names["macos-universal"]
    with zipfile.ZipFile(signed_zip, "w", zipfile.ZIP_DEFLATED) as packed:
        for name in members:
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.external_attr = 0o755 << 16
            packed.writestr(info, (work / name).read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
    out, _ = commands.run("notarytool submit", [
        XCRUN, "notarytool", "submit", str(signed_zip), *notary_credentials(secrets),
        "--wait", "--timeout", "30m", "--output-format", "json"], timeout=1860)
    try:
        response = json.loads(out)
    except json.JSONDecodeError:
        raise SigningError("notarytool submit: invalid JSON response") from None
    if not isinstance(response, dict) or response.get("status") != "Accepted":
        raise SigningError(redact("notarytool: the CLI ZIP was not Accepted", secrets))
    identifier = submission_uuid(response.get("id"))
    staged.write_bytes(signed_zip.read_bytes())
    evidence = update_evidence(root, apple_signing={
        "performed": True, "identity_sha1": identity,
        "notarization": "Accepted", "log_id": identifier})
    return evidence


def build_universal(root, config, require_execution):
    mac = root / "build" / "macos-universal"
    if any(path.is_symlink() for path in (mac, *mac.parents)):
        raise ValueError("universal build area must not traverse symlinks")
    if mac.exists():
        shutil.rmtree(mac)
    mac.mkdir(parents=True)
    slices = []
    for target in ("macos-x64", "macos-arm64"):
        executable = root / "build" / target / config["cli"]
        manifest = verify(root, target, executable)
        if require_execution and manifest.get("execution") != "passed":
            raise ValueError("CLI release requires a natively tested macOS slice: " + target)
        slices.append(executable)
    universal = mac / config["cli"]
    subprocess.run(["lipo", "-create", str(slices[0]), str(slices[1]), "-output", str(universal)],
                   check=True)
    for arch in ("x86_64", "arm64"):
        subprocess.run(["lipo", str(universal), "-verify_arch", arch], check=True)
    universal.chmod(0o755)
    # Stage the runtime here: this function clears build/macos-universal, so the
    # library left there by an earlier assembly is gone and a later chmod would
    # fail with a bare FileNotFoundError (observed in run 50419777843).
    runtime_mac = verify_ort(root, "macos-arm64")
    shutil.copyfile(runtime_mac, mac / "libonnxruntime.1.23.2.dylib")
    (mac / "libonnxruntime.1.23.2.dylib").chmod(0o755)
    return mac


def pack(directory, names, archive):
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as packed:
        for name in names:
            path = directory / name
            info = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            info.external_attr = (0o755 if name != "onnxruntime.dll" and not name.endswith(".txt")
                                  else 0o644) << 16
            packed.writestr(info, path.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)


def update_evidence(root, apple_signing=None, dist_assets=None):
    """Rewrite build/cli-release.json, preserving verified staged asset hashes."""
    from sign_release import release_policies
    root = Path(root).resolve()
    path = root / "build" / "cli-release.json"
    if not path.is_file() or path.is_symlink():
        raise ValueError("staged CLI release evidence is missing: build/cli-release.json")
    evidence = json.loads(path.read_text(encoding="utf-8"))
    if evidence.get("schema") != 1:
        raise ValueError("staged CLI release evidence has an unsupported schema")
    if apple_signing is not None:
        evidence["apple_signing"] = apple_signing
        for entry in evidence["assets"]:
            if "apple_signing" in entry:
                entry["apple_signing"] = apple_signing
    for entry in evidence["assets"]:
        # Re-verify against the canonical staging location, never against the
        # published copy: evidence must bind the bytes this pipeline produced.
        staged = root / "build" / "cli-release" / entry["asset"]
        if not staged.is_file() or staged.is_symlink():
            raise ValueError("staged CLI asset is missing: " + entry["asset"])
        # Evidence always reflects the actual staged bytes: signing replaces the
        # macOS ZIP in place, so its recorded hash must be re-verified here.
        entry["sha256"] = sha256(staged)
        entry["bytes"] = staged.stat().st_size
    if dist_assets is not None:
        for entry in evidence["assets"]:
            staged = root / "build" / "cli-release" / entry["asset"]
            destination = dist_assets[entry["asset"]]
            if sha256(staged) != sha256(destination) \
                    or staged.stat().st_size != destination.stat().st_size:
                raise ValueError("published CLI asset differs from the staged bytes: " + entry["asset"])
            entry["path"] = "dist/" + destination.name
    apple_policy, _ = release_policies(root)
    performed = evidence.get("apple_signing", {}).get("performed") is True
    if apple_policy and not performed:
        raise ValueError("Apple signing policy requires signed CLI release assets")
    path.write_text(json.dumps(evidence, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    return evidence


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--publish-stage", action="store_true",
                        help="copy the staged assets into dist/ and bind their final hashes")
    args = parser.parse_args()
    root = args.root.resolve()
    config = load_config(root, initialized=True, repository=os.environ.get("GITHUB_REPOSITORY"))
    cli = config["cli"]
    revision = commit(root)
    evidence_path = root / "build" / "cli-release.json"
    if args.publish_stage:
        evidence = json.loads(evidence_path.read_text(encoding="utf-8"))
        dist = root / "dist"
        dist.mkdir(exist_ok=True)
        mapping = {entry["asset"]: dist / entry["asset"] for entry in evidence["assets"]}
        for staged, destination in mapping.items():
            shutil.copyfile(root / "build" / "cli-release" / staged, destination)
        update_evidence(root, dist_assets=mapping)
        print(json.dumps({"published": [Path(entry["path"]).name for entry in evidence["assets"]]}))
        return
    outputs = build_release(root, config, revision)
    evidence_path.write_text(json.dumps(outputs, indent=2, ensure_ascii=False) + "\n",
                             encoding="utf-8")
    print(json.dumps({"staged": [entry["asset"] for entry in outputs["assets"]],
                      "commit": revision}))


def build_release(root, config, revision):
    """Verify provenance, stage the three release ZIPs and bind their hashes."""
    from sign_release import release_policies
    cli = config["cli"]
    names = asset_names(cli)
    staging = root / "build" / "cli-release"
    if any(path.is_symlink() for path in (staging, *staging.parents)):
        raise ValueError("CLI release staging must not traverse symlinks")
    if staging.exists():
        shutil.rmtree(staging)
    staging.mkdir(parents=True)
    universal = build_universal(root, config, True)
    for target in ("windows-x64", "windows-arm64"):
        executable = root / "build" / target / (cli + ".exe")
        manifest = verify(root, target, executable)
        if manifest.get("execution") != "passed":
            raise ValueError("CLI release requires a natively tested executable: " + target)
        verify_ort(root, target)
    pack(universal, [cli, "libonnxruntime.1.23.2.dylib"],
         staging / names["macos-universal"])
    entries = [{"asset": names["macos-universal"],
                "path": "build/cli-release/" + names["macos-universal"],
                "sha256": sha256(staging / names["macos-universal"]),
                "bytes": (staging / names["macos-universal"]).stat().st_size,
                "targets": ["macos-x64", "macos-arm64"], "apple_signing": {"performed": False}}]
    for target, key in (("windows-x64", "windows-x64"), ("windows-arm64", "windows-arm")):
        executable = root / "build" / target / (cli + ".exe")
        runtime = root / "build" / target / "onnxruntime.dll"
        archive = staging / names[key]
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as packed:
            info = zipfile.ZipInfo(cli + ".exe", date_time=(1980, 1, 1, 0, 0, 0))
            info.external_attr = 0o755 << 16
            packed.writestr(info, executable.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
            info = zipfile.ZipInfo("onnxruntime.dll", date_time=(1980, 1, 1, 0, 0, 0))
            info.external_attr = 0o644 << 16
            packed.writestr(info, runtime.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)
        entries.append({"asset": names[key],
                        "path": "build/cli-release/" + names[key],
                        "sha256": sha256(archive), "bytes": archive.stat().st_size,
                        "targets": [target], "apple_signing": {"performed": False}})
    apple_policy, windows_policy = release_policies(root)
    return {
        "schema": 1, "cli": cli, "version": config["version"], "commit": revision,
        "created_at": datetime.now(timezone.utc).isoformat(),
        "apple_signing_policy": apple_policy, "windows_signing_policy": windows_policy,
        "apple_signing": {"performed": False},
        "assets": entries,
    }


if __name__ == "__main__":
    main()
