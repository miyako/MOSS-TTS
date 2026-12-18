import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
STARTERS = ROOT / "cli-starters"


def json_line(value):
    return (json.dumps(value, ensure_ascii=False, separators=(",", ":")) + "\n").encode("utf-8")


class ContractTests:
    @classmethod
    def setUpClass(cls):
        selected = os.environ.get("TEST_CLI_LANGUAGE")
        if selected not in (None, "none", "go", "rust", "cpp"):
            raise RuntimeError("TEST_CLI_LANGUAGE must be none, go, rust, or cpp")
        if selected == "none":
            raise unittest.SkipTest("CLI toolchains disabled by TEST_CLI_LANGUAGE=none")
        if selected is not None and selected != cls.language:
            raise unittest.SkipTest("TEST_CLI_LANGUAGE selects " + selected)

        config_path = ROOT / "template.json"
        config = json.loads(config_path.read_text(encoding="utf-8")) if config_path.exists() else {}
        initialized = config.get("initialized", False) or (ROOT / "cli").is_dir()
        if initialized:
            configured = config.get("language")
            if configured not in ("go", "rust", "cpp"):
                raise RuntimeError("initialized template.json must configure a CLI language")
            if configured != cls.language:
                if selected is not None:
                    raise RuntimeError(
                        "TEST_CLI_LANGUAGE selects " + selected
                        + " but template.json configures " + configured
                    )
                raise unittest.SkipTest("initialized template selects " + configured)
            original = ROOT / "cli"
            executable_name = config["cli"]
        else:
            original = STARTERS / cls.language
            executable_name = "component-cli"
        if not original.is_dir():
            raise RuntimeError("missing CLI source directory: " + str(original))

        def unavailable(message):
            if selected is not None:
                raise RuntimeError("selected " + cls.language + " toolchain unavailable: " + message)
            raise unittest.SkipTest("unavailable toolchain: " + message)

        missing = [tool for tool in cls.tools if shutil.which(tool) is None]
        if missing:
            unavailable(", ".join(missing))
        compiler = None
        if cls.language == "cpp" and os.name != "nt":
            compiler = next(
                (shutil.which(tool) for tool in ("c++", "g++", "clang++") if shutil.which(tool)),
                None,
            )
            if compiler is None:
                unavailable("C++17 compiler")
        scratch = tempfile.TemporaryDirectory(prefix=".cli-test path ", dir=Path(__file__).parent)
        cls.addClassCleanup(scratch.cleanup)
        root = Path(scratch.name)
        source = root / "source"
        shutil.copytree(original, source)
        environment = os.environ.copy()
        executable_name += ".exe" if os.name == "nt" else ""
        execution_directory = root / "executables with spaces"
        execution_directory.mkdir()
        cls.executable = execution_directory / executable_name
        if cls.language == "go":
            environment.pop("GOOS", None)
            environment.pop("GOARCH", None)
            environment["CGO_ENABLED"] = "0"
            environment.update(
                GOCACHE=str(root / "go-cache"),
                GOPATH=str(root / "go-path"),
                GOTOOLCHAIN="local",
                GOPROXY="off",
                GOSUMDB="off",
            )
            commands = [["go", "build", "-o", str(cls.executable), "."]]
        elif cls.language == "rust":
            environment.pop("CARGO_BUILD_TARGET", None)
            environment["CARGO_TARGET_DIR"] = str(root / "target")
            built_executable = root / "target" / "release" / executable_name
            commands = [["cargo", "build", "--release", "--offline", "--locked"]]
        else:
            build = root / "build"
            built_executable = build / executable_name
            commands = [
                ["cmake", "-S", str(source), "-B", str(build),
                 "-DCMAKE_BUILD_TYPE=Release",
                 *([] if os.name == "nt" else [f"-DCMAKE_CXX_COMPILER={compiler}"]),
                 *(["-A", "x64"] if os.name == "nt" else [])],
                ["cmake", "--build", str(build), "--config", "Release"],
            ]
        for command in commands:
            result = subprocess.run(
                command, cwd=source, env=environment, capture_output=True, timeout=600
            )
            if result.returncode:
                raise RuntimeError(
                    "build failed: " + repr(command) + "\n"
                    + result.stdout.decode("utf-8", errors="replace")
                    + result.stderr.decode("utf-8", errors="replace")
                )
        if cls.language == "cpp" and not built_executable.exists():
            built_executable = build / "Release" / executable_name
        if cls.language != "go":
            shutil.copy2(built_executable, cls.executable)
        cls.version = str(config.get("version") or "0.1.0")

    def assert_result(self, arguments, status, stdout, stderr, stdin=b""):
        result = subprocess.run(
            [os.fspath(self.executable), *arguments],
            input=stdin, capture_output=True, timeout=20,
        )
        self.assertEqual(result.returncode, status, result)
        self.assertEqual(result.stdout, stdout)
        self.assertEqual(result.stderr, stderr)
        return result

    def run_capture(self, arguments, stdin=b""):
        return subprocess.run(
            [os.fspath(self.executable), *arguments],
            input=stdin, capture_output=True, timeout=20,
        )

    # ---------- version surface ----------

    def test_version_flag(self):
        self.assert_result(
            ["--version"], 0,
            json_line({
                "backend": "onnxruntime",
                "execution_provider": "cpu",
                "protocol": 1,
                "version": self.version,
            }),
            b"",
        )

    def test_version_literal(self):
        # Bump version rewrites this literal version response surface.
        self.assert_result(
            ["--version"], 0,
            b'{"backend":"onnxruntime","execution_provider":"cpu",'
            b'"protocol":1,"version":"0.1.0"}\n',
            b"",
        )

    def test_version_subcommand(self):
        self.assert_result(
            ["version"], 0,
            json_line({
                "backend": "onnxruntime",
                "execution_provider": "cpu",
                "protocol": 1,
                "version": self.version,
            }),
            b"",
        )

    def test_no_arguments(self):
        self.assert_result(
            [], 2, b"",
            json_line({
                "error": {"code": "invalid_arguments",
                          "message": "expected a subcommand or --version"},
                "protocol": 1,
            }),
        )

    def test_devices_declared_capability(self):
        self.assert_result(
            ["devices", "--json"], 0,
            json_line({
                "detail": "this build has no audio playback subsystem; use output.mode \"file\"",
                "devices": [],
                "playback_available": False,
                "protocol": 1,
                "version": self.version,
            }),
            b"",
        )

    # ---------- model cache state ----------

    def test_models_missing_cache(self):
        result = self.run_capture(["models", "--json", "--cache-folder", "missing-models-probe"])
        self.assertEqual(result.returncode, 0, result)
        document = json.loads(result.stdout.decode("utf-8"))
        self.assertEqual(document["protocol"], 1)
        models = {entry["role"]: entry for entry in document["models"]}
        self.assertEqual(set(models), {"tts", "codec"})
        self.assertEqual(models["tts"]["repository"], "OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX")
        self.assertEqual(models["codec"]["repository"], "OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX")
        self.assertFalse(models["tts"]["cached"])
        self.assertFalse(models["codec"]["cached"])
        self.assertEqual(len(models["tts"]["files"]), 10)
        self.assertEqual(len(models["codec"]["files"]), 6)
        self.assertEqual(len(models["tts"]["missing_files"]), 10)
        self.assertEqual(len(models["codec"]["missing_files"]), 6)
        for entry in models.values():
            self.assertEqual(entry["corrupt_files"], [])
            self.assertEqual(entry["cache_folder"], "missing-models-probe")
            for file_entry in entry["files"]:
                self.assertRegex(file_entry["sha256"], r"^[0-9a-f]{64}$")

    def test_voices_missing_model(self):
        result = self.run_capture(
            ["voices", "--json", "--cache-folder", "missing-models-probe"]
        )
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, b"")
        error = json.loads(result.stderr.decode("utf-8"))
        self.assertEqual(error["protocol"], 1)
        self.assertEqual(error["error"]["code"], "model_load_failed")
        self.assertTrue(
            error["error"]["details"]["file"].endswith("browser_poc_manifest.json"),
            error["error"]["details"],
        )

    def test_voices_quoted_cache_folder(self):
        folder = Path(self.__class__.executable).parent / "quoted cache ünïcode"
        result = self.run_capture(["voices", "--json", "--cache-folder", os.fspath(folder)])
        self.assertEqual(result.returncode, 1)
        error = json.loads(result.stderr.decode("utf-8"))
        expected = folder / "OpenMOSS-Team" / "MOSS-TTS-Nano-100M-ONNX" / "browser_poc_manifest.json"
        self.assertEqual(error["error"]["details"]["file"], os.fspath(expected))

    # ---------- synthesis request validation ----------

    def test_synthesize_missing_request_file(self):
        result = self.run_capture(["synthesize", "--request", "missing-request-probe.json"])
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, b"")
        error = json.loads(result.stderr.decode("utf-8"))
        self.assertEqual(error["error"]["code"], "io")
        self.assertEqual(error["error"]["message"], "failed to read request file")
        self.assertEqual(error["error"]["details"]["file"], "missing-request-probe.json")

    def test_synthesize_protocol_mismatch(self):
        request = json.dumps(
            {"protocol": 2, "operation": "synthesize", "text": "x", "rate": 1.0,
             "output": {"mode": "file"}}
        ).encode("utf-8")
        self.assert_result(
            ["synthesize", "--request", "-"], 1, b"",
            json_line({
                "error": {"code": "protocol_mismatch",
                          "message": "unsupported protocol 2: this build speaks protocol 1"},
                "protocol": 1,
            }),
            stdin=request,
        )

    def test_synthesize_empty_text(self):
        request = json.dumps(
            {"protocol": 1, "operation": "synthesize", "text": "", "rate": 1.0,
             "output": {"mode": "file", "file": "out.wav"}}
        ).encode("utf-8")
        self.assert_result(
            ["synthesize", "--request", "-"], 2, b"",
            json_line({
                "error": {"code": "empty_text",
                          "message": "text must be non-empty and not whitespace only"},
                "protocol": 1,
            }),
            stdin=request,
        )

    def test_synthesize_whitespace_text(self):
        request = json.dumps(
            {"protocol": 1, "operation": "synthesize", "text": " \n\t ", "rate": 1.0,
             "output": {"mode": "file", "file": "out.wav"}}
        ).encode("utf-8")
        result = self.run_capture(["synthesize", "--request", "-"], stdin=request)
        self.assertEqual(result.returncode, 2)
        error = json.loads(result.stderr.decode("utf-8"))
        self.assertEqual(error["error"]["code"], "empty_text")

    def test_synthesize_missing_output_file(self):
        request = json.dumps(
            {"protocol": 1, "operation": "synthesize", "text": "hi", "rate": 1.0,
             "output": {"mode": "file"}}
        ).encode("utf-8")
        self.assert_result(
            ["synthesize", "--request", "-"], 2, b"",
            json_line({
                "error": {"code": "invalid_argument",
                          "details": {"field": "output.file"},
                          "message": "output.file is required for file and both modes"},
                "protocol": 1,
            }),
            stdin=request,
        )

    def test_synthesize_unknown_field(self):
        request = json.dumps(
            {"protocol": 1, "operation": "synthesize", "text": "hi", "rate": 1.0,
             "speed": 2.0, "output": {"mode": "file", "file": "out.wav"}}
        ).encode("utf-8")
        result = self.run_capture(["synthesize", "--request", "-"], stdin=request)
        self.assertEqual(result.returncode, 2)
        error = json.loads(result.stderr.decode("utf-8"))
        self.assertEqual(error["error"]["code"], "invalid_arguments")
        self.assertIn("unknown field `speed`", error["error"]["details"]["parse_error"])

    def test_synthesize_not_json(self):
        result = self.run_capture(
            ["synthesize", "--request", "-"], stdin=b"not json at all"
        )
        self.assertEqual(result.returncode, 2)
        error = json.loads(result.stderr.decode("utf-8"))
        self.assertEqual(error["error"]["code"], "invalid_arguments")
        self.assertIn("parse_error", error["error"]["details"])

    def test_synthesize_rate_rejected(self):
        request = json.dumps(
            {"protocol": 1, "operation": "synthesize", "text": "hi", "rate": 2.0,
             "output": {"mode": "file", "file": "out.wav"}}
        ).encode("utf-8")
        result = self.run_capture(["synthesize", "--request", "-"], stdin=request)
        self.assertEqual(result.returncode, 2)
        error = json.loads(result.stderr.decode("utf-8"))
        self.assertEqual(error["error"]["code"], "unsupported_option")
        self.assertEqual(error["error"]["details"]["field"], "rate")

    def test_synthesize_missing_models_not_cached(self):
        scratch = tempfile.mkdtemp(prefix="empty cache ")
        self.addClassCleanup(shutil.rmtree, scratch, True)
        request = json.dumps(
            {"protocol": 1, "operation": "synthesize", "text": "hi", "rate": 1.0,
             "output": {"mode": "file", "file": os.path.join(scratch, "out.wav")}}
        ).encode("utf-8")
        result = self.run_capture(
            ["synthesize", "--request", "-", "--cache-folder", os.path.join(scratch, "cache")],
            stdin=request,
        )
        self.assertEqual(result.returncode, 2)
        error = json.loads(result.stderr.decode("utf-8"))
        self.assertEqual(error["error"]["code"], "model_not_cached")
        self.assertTrue(error["error"]["details"]["missing_files"])

    # ---------- argument surface ----------

    def test_unknown_subcommand(self):
        result = self.run_capture(["definitely-not-a-command"])
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, b"")
        self.assertTrue(result.stderr.startswith(b"error:"), result.stderr)

    @unittest.skipUnless(os.name == "posix", "raw byte arguments require POSIX")
    def test_malformed_utf8(self):
        malformed = [
            b"\x80", b"\xff", b"\xc0\xaf", b"\xc2", b"\xe2\x82", b"\xf0\x80\x80\x80",
            b"valid\xfe",
        ]
        for value in malformed:
            for arguments in (
                [value],
                [b"synthesize", b"--request", value],
                [b"--version", value],
            ):
                with self.subTest(arguments=arguments):
                    result = subprocess.run(
                        [os.fspath(self.executable), *arguments],
                        capture_output=True, timeout=20,
                    )
                    self.assertEqual(result.returncode, 2, result)
                    self.assertEqual(result.stdout, b"")
                    self.assertTrue(result.stderr, result)


class GoCLI(ContractTests, unittest.TestCase):
    language = "go"
    tools = ("go",)


class RustCLI(ContractTests, unittest.TestCase):
    language = "rust"
    tools = ("cargo", "rustc")


class CppCLI(ContractTests, unittest.TestCase):
    language = "cpp"
    tools = ("cmake",)


if __name__ == "__main__":
    unittest.main()
