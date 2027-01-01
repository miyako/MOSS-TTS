# MOSS-TTS for 4D

A **4D component** that turns text into natural speech inside your 4D
applications. It bundles the `moss-tts` native executable, which runs the
[MOSS-TTS-Nano-100M](https://huggingface.co/OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX)
neural text-to-speech models locally — no cloud service, no per-request cost,
no audio leaves the machine.

- **Audience**: 4D developers (20.x, 21.x) on macOS (Apple Silicon and Intel)
  and Windows (x64).
- **Output**: 48 kHz stereo PCM16 WAV files.
- **Languages**: English, Chinese, Japanese and other languages covered by the
  MOSS-TTS-Nano frontend; long text is chunked automatically with natural
  pauses between chunks.
- **Voices**: 18 built-in voices plus enrolled voice profiles cloned from a
  short reference WAV.
- **Architecture**: host code calls the component class `cs.Moss.TTS`; the
  component launches its bundled CLI as a separate process through
  `4D.SystemWorker`. The CLI binary and the ONNX Runtime shared library ship in
  the component's `Resources/bin/` — there is no native 4D plug-in and no
  plug-in installation step.

## Install

In your host project's **Dependency manager**, add the GitHub dependency
`miyako/MOSS-TTS` and select a released version, or declare it in
`Project/Sources/dependencies.json`:

```json
{
  "version": 2100,
  "dependencies": {
    "MOSS-TTS": {"github": "miyako/MOSS-TTS", "tag": "0.1.0"}
  }
}
```

The component's class namespace is `Moss` — your code writes `cs.Moss.TTS`.
(Inside the component itself, code uses `cs.TTS`.)

## Download the models once

The models are **not** bundled (about 763 MB for both halves). Download them
once per machine into the CLI's cache folder:

```sh
moss-tts download-model   # downloads and hash-verifies both model pairs
moss-tts models --json    # reports cached files and any corrupt ones
moss-tts doctor --json    # validates runtime, models, normalizer and voices
```

(`moss-tts` is the standalone CLI from the release assets, or the component's
bundled copy under `MOSS-TTS.4dbase/Contents/Resources/bin/`.)

Default cache locations:

| Platform | Path |
| --- | --- |
| macOS | `~/Library/Caches/moss-tts/models/OpenMOSS-Team/` |
| Windows | `%LOCALAPPDATA%\moss-tts\models\OpenMOSS-Team\` |

Pass `options.cacheFolder` (or `--cache-folder`) to use a different location,
for example a read-only shared folder on a server.

## Quick start

```4d
var $tool : cs.Moss.TTS
var $result : Object

$tool:=cs.Moss.TTS.new("macOS-universal")   // or "Windows-x64"

$options:=New object("text"; "Hello from 4D. This speech was generated locally."; "outputFile"; "/Users/me/Desktop/hello.wav"; "overwrite"; True)
$result:=$tool.synthesize($options)
If ($result.ok)
    ALERT("Generated "+String($result.value.audio.duration_seconds)+" seconds of audio.")
Else
    ALERT($result.error.code+": "+$result.error.message)
End if
```

> **4D note (macOS)**: pass the output path as a POSIX path
> (`File(...; fk posix path).path` or a plain `/Users/...` string). On Windows
> use the platform path. A relative path resolves against the CLI process'
> current directory — prefer absolute paths.

## API reference

All methods are **synchronous**. Success returns
`{ok:true, stdout, stderr, exitCode:0, value:{...}}` where `value` is the
decoded CLI protocol response. Failure returns
`{ok:false, error:{code, message{, details}}}`; CLI errors carried in stderr
JSON are parsed into `error.code`/`error.message`/`error.details`, and process
output/status are preserved when available.

| Method | Purpose |
| --- | --- |
| `new(target)` | Constructor; `target` is `"macOS-universal"` or `"Windows-x64"` |
| `version()` | CLI version and backend info |
| `models(cacheFolder)` | List model pairs and cache state |
| `voices(cacheFolder)` | Built-in and enrolled voices |
| `doctor(cacheFolder)` | Validate runtime, models, normalizer, voices |
| `synthesize(options)` | Convert text to a WAV file (see below) |

`synthesize(options)` — `text` (Text, required) and `outputFile` (Text,
required); all other keys are optional:

| Option | Type | Meaning |
| --- | --- | --- |
| `voice` | Text | Built-in voice name (e.g. `"Junhao"`) or an enrolled profile name |
| `language` | Text | Force a language; otherwise detected per chunk |
| `seed` | Number | Fixed seed for deterministic output |
| `sampleMode` | Text | `"fixed"`, `"full"` or `"greedy"` |
| `normalizeText` | Boolean | Text normalization (default true) |
| `rate` | Number | Speech rate factor |
| `mono` | Boolean | Mono output instead of stereo |
| `maxNewFrames`, `chunkTokenBudget`, `threads` | Number | Engine tuning limits |
| `model`, `codecModel` | Text | Alternate model pair names |
| `cacheFolder` | Text | Alternate model cache folder |
| `requestFolder` | Text | Folder for the temporary request file |
| `timeout` | Number | CLI timeout in seconds, 1–3600 (default 300) |
| `overwrite` | Boolean | Overwrite an existing output file |

Decoded `value` shape for synthesis:

```json
{"protocol":1,"request_id":null,"status":"completed",
 "audio":{"file":"/path/hello.wav","sample_rate":48000,"channels":2,
          "samples":295680,"duration_seconds":6.16},
 "frames":31,"text_chunks":["Hello from 4D."]}
```

### Voice cloning (enrolled profiles)

Encode a short reference WAV (the person speaking) into a reusable profile,
then use its name as `voice`:

```sh
moss-tts encode-voice --request encode.json
```

where `encode.json` is a protocol-v1 request naming the reference WAV, the
profile name and the exact transcript (schema in
`Documentation/Classes/TTS.md`). Then use `"voice"; "me"` in `synthesize`.

Profiles are stored under the cache folder's `profiles/` directory and travel
with the cache — copy that folder to deploy a voice.

## Documentation

| Document | Contents |
| --- | --- |
| [`Documentation/Architecture.md`](Documentation/Architecture.md) | Process boundary, request-to-WAV flow, model roles, decode loop, packaging |
| [`Documentation/CLI.md`](Documentation/CLI.md) | Every command, flag, exit status and protocol-v1 schema |
| [`Documentation/Models.md`](Documentation/Models.md) | Pinned model pairs, file hashes, cache layout, verification |
| [`Documentation/VoiceCloning.md`](Documentation/VoiceCloning.md) | Reference recordings, `encode-voice`, profile files, consent |
| [`Documentation/Troubleshooting.md`](Documentation/Troubleshooting.md) | Symptom, cause, check and fix for real failure codes |
| [`Documentation/Licensing.md`](Documentation/Licensing.md) | Component, dependency, ONNX Runtime and model notices |
| [`Documentation/Classes/TTS.md`](component/MOSS-TTS/Documentation/Classes/TTS.md) | 4D class API reference shipped inside the component |

## Host project (this repository)

[`host/`](host/) is a minimal standalone 4D project that verifies the
component end to end: it synthesizes English and Japanese text through
`cs.Moss.TTS` and checks the WAV output. Open it with 4D or run headlessly
with [tool4d](https://developer.4d.com/docs/20/Admin/cli#tool4d):

```sh
tool4d /path/to/host/Project/MOSS-TTS-Host.4DProject \
  --skip-onstartup --startup-method=Main --dataless \
  --user-param=/path/to/request.json
```

The request JSON names the status and output files; the status file ends with
`{"success":true,"finished":true}` on success.

## CLI reference

`moss-tts` speaks UTF-8 JSON lines (LF-terminated, protocol version 1) and
never uses a shell. The component quotes every argument itself.

| Invocation | Status / stdout / stderr |
| --- | --- |
| `moss-tts --version` | 0 / `{"protocol":1,"version":"21.0.1"}` + LF / empty |
| `moss-tts synthesize --request r.json` | 0 / synthesis response + LF / empty |
| `moss-tts voices --json [--cache-folder D]` | 0 / voice list + LF |
| `moss-tts models --json [--cache-folder D]` | 0 / model cache state + LF |
| `moss-tts devices --json` | 0 / declared no-playback capability |
| `moss-tts status [--job-id ID]` | 0 / process and cache summary |
| `moss-tts doctor --json [--cache-folder D]` | 0 / health report |
| `moss-tts download-model [--cache-folder D]` | 0 / downloads both model pairs |
| `moss-tts encode-voice --request r.json` | 0 / profile written |
| `moss-tts serve` | 2 / empty / `unsupported_option` (no persistent worker in this build) |
| Invalid/unknown/missing/duplicate args (after parsing) | 2 / empty / error JSON + LF |
| Unknown flag or malformed command line (parser) | 2 / empty / parser diagnostics on stderr |

Errors use one JSON line:

```json
{"protocol":1,"error":{"code":"invalid_arguments","message":"expected a protocol-v1 request file"}}
```

Request files (`synthesize`, `encode-voice`) are protocol-v1 JSON objects;
see `Documentation/Classes/TTS.md` in the component for the full schemas.

## Release assets

Each release provides:

| Asset | Contents |
| --- | --- |
| `MOSS-TTS.zip` | The 4D component (compiled `.4dbase` with bundled CLI) |
| `moss-tts-cli-macos-universal.zip` | Standalone macOS universal CLI + ONNX Runtime |
| `moss-tts-cli-windows-x64.zip` | Standalone Windows x64 CLI + ONNX Runtime |
| `moss-tts-cli-windows-arm.zip` | Standalone Windows ARM64 CLI + ONNX Runtime |

The Windows executables are Authenticode signed via
[4d-windows-signing](https://github.com/miyako/4d-windows-signing); the macOS
binaries are signed and notarized. The standalone CLI zips are for scripting
and CI use outside 4D — 4D applications should use the component, which
resolves the bundled executable itself. The static-linked Rust runtime means
the only sidecar file is the ONNX Runtime shared library, shipped beside the
executable in every asset.

## Notes and limits

- The bundled CLI is **synchronous** with a finite timeout; synthesis of long
  text is chunked automatically. For interactive UI responsiveness, call
  `synthesize` from a worker process (`CALL WORKER`).
- Output is deterministic for a fixed `seed`; different seeds produce
  different but equally valid readings. Order and chunk boundaries are stable
  for identical inputs.
- The `devices` command reports `playback_available:false`: this build writes
  files only and never opens an audio device.
- Model licensing: the MOSS-TTS-Nano-100M and MOSS-Audio-Tokenizer models are
  subject to their upstream licenses on Hugging Face. Redistribution notices
  for the bundled runtime are in the component's `Resources/licenses/`.
- The component is a CLI-backed 4D component, **not** a native 4D plug-in;
  installing the component never satisfies a plug-in installation requirement
  because no plug-in is involved.

## Development

`AGENTS.md` is the canonical implementation and acceptance playbook
(THINK / ASK → RUN). Local unsigned acceptance:

```sh
python3 scripts/doctor.py --root .
python3 scripts/test_4d.py --root . --tool4d /path/to/tool4d
python3 scripts/compile_component.py --root . --tool4d /path/to/tool4d
python3 scripts/package_component.py --root . --repository miyako/MOSS-TTS \
  --tag 0.1.0 --unpack-test
```

CI (GitHub Actions) builds all native targets from the same revision, runs the
CLI contract vectors, real 4D source and compiled host tests, and publishes
`MOSS-TTS.zip` plus the three CLI asset zips on tagged releases.

## Release pipeline and maintenance

Releases are driven by two Actions workflows (`CI`, `Build`), with Build performing the version bump and prepared-source preflight,
whose semantics are pinned by the bounded configuration in
`workflow-contract.json` and validated offline with
`python3 scripts/workflow_contract.py --root .` (pinned parser from
`tooling/requirements-workflow.txt`).

Component release tags are **prefix-free** SemVer — `0.1.0`, never `v0.1.0` —
and must never be confused with 4D's host-aligned
[Follow 4D version](https://blog.4d.com/follow-4d-version-a-smarter-way-to-manage-your-dependencies/)
scheme, which uses LTS tags such as `20.2.3` and R-release tags such as
`20R3.2` for host-version-aligned dependency resolution. Ordinary component
versions like `0.1.0` do not activate Follow 4D compatibility.

Apple signing and notarization credentials are user-owned; a maintainer sets
the six repository secrets once per repository with
`zsh scripts/set-release-secrets.sh OWNER/REPOSITORY`
(see AGENTS.md, section *user-owned-credential-setup-and-reuse*). Windows
Authenticode signing of the bundled CLI goes through the centrally authorized
[4d-windows-signing](https://github.com/miyako/4d-windows-signing) workflow.


## Component package layout and releases

The authoritative component version is stored in the root `Info.plist` and is
synchronized with `package.json`, `template.json`, CLI metadata, documentation
and host contracts. Release archives contain `<repository>.4dbase/Contents/`
with `Contents/Info.plist` and the component resources under `Contents/`.

For tool4d 20.8 host acceptance only, `scripts/test_4d.py` stages a temporary
exact-byte runtime view with the archived `.4DZ`, `Resources`, and `Libraries`
adjacent to one another. This view is test-only and is never substituted for the
strict `Contents/`-based release ZIP.

Run **Build** on `main` with the optional semantic `mode` input (patch is the
default). One dispatch bumps and synchronizes the plist and other version
surfaces, commits the prepared source, validates that exact commit, and uses
the bumped version as the prefix-free tag. The former standalone version-bump
workflow is no longer used. Existing tags, releases and signing policy entries
are not rewritten.
