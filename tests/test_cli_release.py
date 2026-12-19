"""Standalone CLI release staging: evidence hashes and publish-stage integrity."""
import json
import shutil
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
import cli_release
import test_delivery


class CliReleaseTests(unittest.TestCase):
    def setUp(self):
        self.fixture = test_delivery.DeliveryTests("test_matrix_only_selected_language")
        self.fixture.setUp()
        self.addCleanup(self.fixture.doCleanups)
        self.root = self.fixture.root
        self.revision = "a" * 40
        staging = self.root / "build" / "cli-release"
        staging.mkdir(parents=True)
        self.assets = []
        for name in ("example-cli-cli-macos-universal.zip", "example-cli-cli-windows-x64.zip",
                     "example-cli-cli-windows-arm.zip"):
            payload = staging / name
            payload.write_bytes(b"staged: " + name.encode())
            self.assets.append({
                "asset": name, "path": "build/cli-release/" + name,
                "sha256": cli_release.sha256(payload), "bytes": payload.stat().st_size,
                "targets": ["macos-arm64"], "apple_signing": {"performed": False}})
        self.evidence = {
            "schema": 1, "cli": "example-cli", "version": "0.1.0", "commit": self.revision,
            "created_at": "2026-01-01T00:00:00+00:00",
            "apple_signing_policy": False, "windows_signing_policy": False,
            "apple_signing": {"performed": False}, "assets": self.assets}
        self.path = self.root / "build" / "cli-release.json"
        self.path.write_text(json.dumps(self.evidence))

    def signed_evidence(self):
        return {**self.evidence, "apple_signing": {
            "performed": True, "identity_sha1": "f" * 40,
            "notarization": "Accepted", "log_id": "12345678-1234-4321-8765-123456789abc"}}

    def test_universal_staging_recreates_the_runtime_beside_the_lipo(self):
        for target in ("macos-x64", "macos-arm64"):
            directory = self.root / "build" / target
            directory.mkdir(parents=True)
            (directory / "example-cli").write_bytes(b"slice: " + target.encode())
        runtime = self.root / "build" / "macos-arm64" / "libonnxruntime.1.23.2.dylib"
        runtime.write_bytes(b"runtime")

        def fake_lipo(command, check):
            if command[1] == "-create":
                Path(command[command.index("-output") + 1]).write_bytes(b"universal")

        with patch.object(cli_release, "verify", return_value={"execution": "passed"}), \
                patch.object(cli_release, "verify_ort", return_value=runtime), \
                patch.object(cli_release.subprocess, "run", side_effect=fake_lipo):
            staged = cli_release.build_universal(self.root, {"cli": "example-cli"}, True)

        self.assertEqual(staged, self.root / "build" / "macos-universal")
        self.assertEqual((staged / "example-cli").read_bytes(), b"universal")
        library = staged / "libonnxruntime.1.23.2.dylib"
        self.assertEqual(library.read_bytes(), b"runtime")
        self.assertEqual(library.stat().st_mode & 0o777, 0o755)

    def test_asset_names_follow_the_configured_cli(self):
        self.assertEqual(cli_release.asset_names("moss-tts"), {
            "macos-universal": "moss-tts-cli-macos-universal.zip",
            "windows-x64": "moss-tts-cli-windows-x64.zip",
            "windows-arm": "moss-tts-cli-windows-arm.zip"})

    def test_evidence_refreshes_hashes_and_rejects_missing_staged_assets(self):
        evidence = cli_release.update_evidence(self.root)
        staged = self.root / "build" / "cli-release" / self.assets[0]["asset"]
        staged.write_bytes(b"re-signed in place")
        evidence = cli_release.update_evidence(self.root, apple_signing={
            "performed": True, "identity_sha1": "f" * 40, "notarization": "Accepted",
            "log_id": "12345678-1234-4321-8765-123456789abc"})
        self.assertEqual(evidence["assets"][0]["sha256"], cli_release.sha256(staged))
        self.assertTrue(evidence["apple_signing"]["performed"])
        self.assertTrue(evidence["assets"][0]["apple_signing"]["performed"])
        staged.unlink()
        with self.assertRaisesRegex(ValueError, "staged CLI asset is missing"):
            cli_release.update_evidence(self.root)

    def test_publish_stage_binds_dist_hashes_and_rejects_tampered_copies(self):
        dist = self.root / "dist"
        dist.mkdir()
        mapping = {entry["asset"]: dist / entry["asset"] for entry in self.assets}
        for name, destination in mapping.items():
            shutil.copyfile(self.root / "build" / "cli-release" / name, destination)
        evidence = cli_release.update_evidence(self.root, dist_assets=mapping)
        self.assertEqual([entry["path"] for entry in evidence["assets"]],
                         ["dist/" + entry["asset"] for entry in self.assets])
        mapping[self.assets[1]["asset"]].write_bytes(b"tampered")
        with self.assertRaisesRegex(ValueError, "differs from the staged bytes"):
            cli_release.update_evidence(self.root, dist_assets=mapping)

    def test_apple_policy_requires_performed_signing(self):
        (self.root / "release-policy.json").write_text(json.dumps(
            {"schema": 1, "apple_notarized_versions": ["*"],
             "windows_authenticode_versions": []}))
        with self.assertRaisesRegex(ValueError, "Apple signing policy"):
            cli_release.update_evidence(self.root)
        evidence = self.signed_evidence()
        self.path.write_text(json.dumps(evidence))
        self.assertTrue(cli_release.update_evidence(self.root)["apple_signing"]["performed"])

    def test_symlinked_evidence_and_wrong_schema_are_rejected(self):
        self.path.unlink()
        self.path.symlink_to(self.root / "build" / "cli-release" / self.assets[0]["asset"])
        with self.assertRaisesRegex(ValueError, "evidence is missing"):
            cli_release.update_evidence(self.root)
        self.path.unlink()
        self.path.write_text(json.dumps({**self.evidence, "schema": 2}))
        with self.assertRaisesRegex(ValueError, "unsupported schema"):
            cli_release.update_evidence(self.root)


if __name__ == "__main__":
    unittest.main()
