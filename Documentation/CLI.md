# moss-tts CLI Reference

The bundled `moss-tts` executable: every command, flag, default, exit status and JSON schema this repository implements.

The executable name is `moss-tts` (`moss-tts.exe` on Windows). It is invoked only by the component's `_CLI`/`_Process` adapter or directly by a developer; see `Documentation/Architecture.md` for why the component wraps a process instead of a plug-in.

## Stream contract

- Exactly one JSON object plus LF on stdout describes the outcome of a run. Nothing else is ever printed to stdout.
- Diagnostics go to stderr. Failures write exactly one JSON error object plus LF, then exit nonzero.
- `download-model` writes human-readable progress (`ok`, `corrupt`, `incomplete`, `fetching`, `progress`, `downloaded`) to stderr while its JSON summary appears on stdout.
- All text is UTF-8. There is no JSON-lines streaming mode in this build: `serve` is not implemented.

## Commands and flags

| Invocation | Flags (default) | Purpose |
| --- | --- | --- |
| `moss-tts --version` | none | Same JSON as `version` |
| `moss-tts version` | none | Protocol, executable version, backend |
| `moss-tts synthesize` | `--request <path\|->` (absent means stdin), `--cache-folder <dir>`, `--model <id>`, `--codec-model <id>`, `--offline` (false) | One-shot synthesis |
| `moss-tts serve` | none | Always fails with `unsupported_option` |
| `moss-tts voices` | `--json` (true), `--cache-folder <dir>` | Built-in and enrolled voices |
| `moss-tts devices` | `--json` (true) | Audio device enumeration (declared empty) |
| `moss-tts models` | `--json` (true), `--cache-folder <dir>` | Model catalog and cache state |
| `moss-tts download-model` | `--model <id>`, `--codec-model <id>`, `--cache-folder <dir>` | Download and verify both halves |
| `moss-tts status` | `--job-id <id>` | One-shot mode status |
| `moss-tts doctor` | `--json` (true), `--cache-folder <dir>` | Model and runtime diagnostics |
| `moss-tts encode-voice` | `--request <path\|->` (required), `--cache-folder <dir>` | Encode a reference WAV into a profile |

Notes that are easy to get wrong:

- `--json` exists on `voices`, `devices`, `models` and `doctor` and defaults to true; there is no non-JSON output mode.
- On `synthesize`, `--model`, `--codec-model` and `--offline` are parsed but ignored. Only `--request` and `--cache-folder` change behaviour; the model is chosen inside the request JSON.
- `status` accepts `--job-id` only. It does not accept `--cache-folder`.
- Model identifiers accepted by `--model`/`--codec-model` are `moss-tts-nano-100m`, `moss-audio-tokenizer-nano`, or the same strings with an `hf://` prefix, plus `default`. Anything else is `invalid_arguments`.

## Exit codes

| Status | Meaning | Codes |
| --- | --- | --- |
| 0 | Success, one JSON object on stdout | - |
| 2 | Caller error: bad arguments, bad request, unsupported option, missing model/cache | `invalid_argument`, `invalid_arguments`, `empty_text`, `unsupported_option`, `language_not_supported`, `voice_not_found`, `voice_profile_invalid`, `prompt_audio_not_found`, `prompt_audio_unsupported`, `prompt_audio_invalid`, `model_not_found`, `model_not_cached`, `unsupported_format`, `invalid_protocol`, `output_file_error`, `audio_device_not_found` |
| 1 | Runtime failure | `protocol_mismatch`, `io`, `model_load_failed`, `model_download_failed`, `backend_error`, `internal_error`, `checksum_mismatch`, `network_error`, `normalization_failed`, `unsupported_platform`, `unsupported_architecture`, `missing_executable`, `launch_failed`, `cancelled`, `timeout`, `process_terminated`, `audio_device_error`, `audio_backpressure` |
| 2 | Argument-parse failure, handled by the argument parser before dispatch | No protocol envelope is printed; see *Argument errors* |

`protocol_mismatch` deliberately exits 1 even though every other request-shape error exits 2. The component does not depend on the status for classification: it parses the stderr JSON. Codes that exist in the enum but are never emitted by this build: `normalization_failed`, `cancelled`, `timeout`, `process_terminated`, `audio_device_error`, `audio_backpressure`, `unsupported_platform`, `unsupported_architecture`, `missing_executable`, `launch_failed`, `model_download_failed`.

## Error envelope

```json
{"protocol":1,"error":{"code":"invalid_argument","message":"output.file is required for file and both modes","details":{"field":"output.file"}}}
```

`details` is omitted when the error carries none. `details` is an object; its keys depend on the failure and name the offending field or the underlying OS error text.

## `synthesize` request schema (protocol 1)

The request is a JSON object read from `--request <path>`, from stdin when the flag is absent, or from stdin when the value is `-`. Unknown fields at any level are rejected with `invalid_arguments`.

| Field | Type | Required | Default | Accepted values and notes |
| --- | --- | --- | --- | --- |
| `protocol` | integer | yes | - | Must be `1`, else `protocol_mismatch` |
| `request_id` | string | no | `null` | Echoed in the response |
| `operation` | string | yes | - | Must be `"synthesize"`; anything else is `unsupported_option` |
| `text` | string | yes | - | Non-blank after trimming (`empty_text`); must not contain NUL (`invalid_argument`) |
| `model` | string | no | `hf://OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX` | One of the two pinned `hf://` repositories, or an existing local directory (`model_not_found`, `unsupported_format`) |
| `codec_model` | string | no | `hf://OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX` | Same rules, codec half |
| `language` | string | no | absent | `auto` or one of `zh`, `en`, `de`, `es`, `fr`, `ja`, `it`, `hu`, `ko`, `ru`, `fa`, `ar`, `pl`, `pt`, `cs`, `da`, `sv`, `el`, `tr`; else `language_not_supported`. Validated only; the engine has no language input |
| `voice` | string | no | `"default"` | Built-in voice name, optionally prefixed `builtin:`, or an enrolled profile name. `"default"` means the manifest's first built-in voice |
| `prompt_audio` | string | no | absent | Path to a reference WAV. Mutually exclusive with a non-default `voice` (`invalid_argument`). Unreadable or unsupported WAV: `prompt_audio_unsupported`; empty audio: `prompt_audio_invalid` |
| `prompt_text` | string | no | absent | Only empty or whitespace-only values are accepted; anything else is `unsupported_option` |
| `execution_provider` | string | no | absent | `"cpu"` only |
| `threads` | integer | no | `0` | 0..1024; used as `max(threads, 1)` intra-op threads |
| `quantization` | string | no | absent | `"auto"` only |
| `sample_mode` | string | no | `"fixed"` | `"fixed"`, `"full"`, `"greedy"` |
| `seed` | integer | no | `1234` | Any i64; cast to u64 for the numpy-compatible RNG |
| `max_new_frames` | integer | no | `375` | 1..3750, per chunk |
| `chunk_token_budget` | integer | no | `75` | 1..375 tokens per chunk |
| `normalize_text` | boolean | no | `false` | Enables the robust normalizer |
| `rate` | number | yes | - | Must equal `1.0`; any other value is `unsupported_option` |
| `output` | object | yes | - | See below |

`output` object:

| Field | Type | Required | Default | Notes |
| --- | --- | --- | --- | --- |
| `mode` | string | yes | - | `"file"` works; `"device"` and `"both"` fail with `unsupported_option` |
| `file` | string | for `file`/`both` | absent | Required for file output, forbidden for device-only output, must not contain NUL, must not be an existing directory, and must not exist unless `overwrite` is true |
| `device` | string | for `device`/`both` | absent | Validated for presence, then rejected because playback is unavailable |
| `mono` | boolean | no | `false` | Mix to one channel instead of codec channel count |
| `overwrite` | boolean | no | `false` | Allow replacing the output file |
| `partial_file_policy` | string | no | `"keep"` | `"keep"` or `"delete"`; accepted and not used |

The component sends `rate: 1.0`, `output.mode: "file"`, `normalize_text` (default true in 4D) and omits `seed` when the option is 0, so a 4D `seed` of 0 reaches the CLI default 1234 rather than the protocol value 0.

## `synthesize` response schema

```json
{"protocol":1,"request_id":null,"status":"completed","text_chunks":["Hello from 4D."],"frames":31,"audio":{"file":"/tmp/hello.wav","sample_rate":48000,"channels":2,"samples":295680,"duration_seconds":6.16}}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `protocol` | integer | Always `1` |
| `request_id` | string or null | Echo of the request field |
| `status` | string | `"completed"` on success; failures use the error envelope instead |
| `text_chunks` | array of string | The chunker output, in order; a chunk that tokenizes to nothing is listed but not synthesized |
| `frames` | integer | Total generated audio frames summed over all chunks |
| `audio.file` | string | The path that was written |
| `audio.sample_rate` | integer | From the codec metadata, not hard-coded |
| `audio.channels` | integer | `1` when `output.mono` is true, otherwise the codec channel count |
| `audio.samples` | integer | Frames written per channel (the shortest channel length, including inserted pauses) |
| `audio.duration_seconds` | number | `samples / sample_rate` |

There is no `version` field in this response. The sample count above is illustrative only; it is not an observed vector.

## `encode-voice`

```sh
moss-tts encode-voice --request encode.json
```

Request fields (unknown fields rejected):

| Field | Type | Required | Default | Notes |
| --- | --- | --- | --- | --- |
| `protocol` | integer | yes | - | Must be `1` (`protocol_mismatch`) |
| `request_id` | string | no | `null` | Echoed |
| `operation` | string | yes | - | Must be `"encode-voice"` |
| `name` | string | yes | - | 1..63 ASCII letters, digits, `-` or `_`, not starting with `-` |
| `prompt_audio` | string | yes | - | Reference WAV path (`prompt_audio_not_found` when unreadable) |
| `prompt_text` | string | no | `null` | Stored verbatim in the profile |
| `output_file` | string | no | `<cache-root>/profiles/<name>.json` | Existing file requires `overwrite` |
| `overwrite` | boolean | no | `false` | Allow replacing an existing profile |

Response (shape only; the values are placeholders):

```json
{"protocol":1,"request_id":null,"status":"completed","voice":"me","file":"<cache-root>/profiles/me.json","frames":0}
```

`frames` is the number of encoded code rows. The written profile is a JSON object with `kind:"moss-tts-voice-profile"`, `schema_version:1`, `name`, `codec_model`, `codec_revision`, `created_at` (Unix seconds), `source_audio_sha256`, `source_duration_seconds`, `source_format` (`wav/<rate>Hz/<channels>ch`, using the rate returned by the reader, that is the codec sample rate after resampling), `prompt_text` and `prompt_audio_codes`. Loading a profile later requires the same codec revision as the pinned model, else `voice_profile_invalid`.

## `version`

```json
{"backend":"onnxruntime","execution_provider":"cpu","protocol":1,"version":"0.1.0"}
```

`version` is the executable's Cargo package version, kept equal to the component version by the release process.

## `models`

```json
{"protocol":1,"models":[{"id":"moss-tts-nano-100m","role":"tts","repository":"OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX","revision":"<pinned commit>","files":[{"path":"tokenizer.model","size":470897,"sha256":"<pinned digest>"}],"total_bytes":672627411,"cache_folder":"/path/to/cache","cached":true,"missing_files":[],"corrupt_files":[]}]}
```

Each entry reports one logical model half: `id`, `role` (`tts` or `codec`), `repository`, pinned `revision`, the pinned `files` with `size` and `sha256`, `total_bytes`, the resolved `cache_folder`, `cached` (all files present at the recorded size), plus `missing_files` and `corrupt_files` arrays of relative paths. Use `tests/cli-contract.json` for the full literal catalog including all digests.

## `voices`

```json
{"protocol":1,"version":"0.1.0","builtin":[{"voice":"Junhao","language":"<from manifest>"}],"enrolled":[{"voice":"me","codec_revision":"<pinned codec revision>","created_at":0}],"profiles_dir":"/path/to/cache/profiles"}
```

Built-in voices come from `browser_poc_manifest.json` inside the TTS model folder, so this command requires the TTS half to be cached; without it the command fails with `model_load_failed` (exit 1). Enrolled entries come from `<cache-root>/profiles/*.json`, sorted by file name; an unparseable profile appears as `{"voice":"<name>","invalid":true}`. Profile file names that fail the name rule are skipped.

## `devices`

```json
{"protocol":1,"version":"0.1.0","playback_available":false,"devices":[],"detail":"this build has no audio playback subsystem; use output.mode \"file\""}
```

## `status`

```json
{"protocol":1,"mode":"one-shot","active_jobs":[],"job_id":null,"detail":"one-shot mode keeps no job registry; use `serve` for job status"}
```

`job_id` echoes `--job-id` when supplied. There is no job registry in this build.

## `doctor`

```json
{"protocol":1,"version":"0.1.0","ok":true,"checks":[{"check":"model:moss-tts-nano-100m","ok":true,"detail":{"status":"cached","corrupt_files":[]}},{"check":"runtime:onnxruntime","ok":true,"detail":{"status":"dynamic","library":"libonnxruntime beside executable"}}]}
```

One `model:<id>` check per catalog entry is followed by a `runtime:onnxruntime` check. A missing model yields `"ok":false` with `detail:{"status":"missing","missing_files":[...],"hint":"run: moss-tts download-model --model <id>"}`. The `runtime:onnxruntime` check is always `ok:true`; it declares the dynamic-link design and does not load the library. `version` here is the executable version string, not the protocol number.

## `download-model`

```json
{"protocol":1,"event":"model_downloaded","tts":{"id":"moss-tts-nano-100m","repository":"OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX","revision":"<pinned commit>","files":[{"path":"tokenizer.model","size":470897,"sha256":"<pinned digest>","downloaded":false}]},"codec":{"id":"moss-audio-tokenizer-nano","repository":"OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX","revision":"<pinned commit>","files":[...]}}
```

`downloaded` is true only for files that were absent before the run; a file re-fetched because it was corrupt or incomplete reports false. When `--codec-model` is omitted the codec half defaults to the pinned codec repository. Every file is size-checked and SHA-256-verified; a mismatch deletes the file and fails with `checksum_mismatch` (exit 1). Progress lines are on stderr.

## Cache folder resolution

1. `--cache-folder <dir>` (or the 4D `cacheFolder` option), used verbatim.
2. The environment variable `MOSS_TTS_CACHE`, when set to a non-blank value, used verbatim.
3. Otherwise `<base>/moss-tts/models`, where `<base>` is `~/Library/Caches` on macOS, `%LOCALAPPDATA%` (falling back to `~/AppData/Local`) on Windows, and `XDG_CACHE_HOME` (falling back to `~/.cache`) on other unix. When no home directory can be determined the command fails with `io`.

Model files live at `<cache-root>/<owner>/<repository>/<file>`. Enrolled voice profiles live at `<cache-root>/profiles/<name>.json`. `MOSS_TTS_CACHE` and `--cache-folder` name the root that contains the `owner` directory, so they are not equivalent to the platform default's `moss-tts/models` suffix on their own.

## Argument errors

Argument-parse failures never reach command dispatch: the parser prints its own usage diagnostic to stderr and exits with status 2. Stdout stays empty because a JSON line is only printed after a command returns successfully, and this class of failure does not use the protocol error envelope.

For everything that is parsed successfully, behaviour is fully specified by the schemas above:

- Missing required flag (for example `encode-voice` without `--request`): parser failure, exit 2, empty stdout.
- Unknown flag or unknown subcommand: parser failure, exit 2, empty stdout.
- No subcommand and no `--version`: `{"protocol":1,"error":{"code":"invalid_arguments","message":"expected a subcommand or --version"}}` on stderr, exit 2, empty stdout.

The exact parser wording is not pinned by `tests/cli-contract.json`; no vector covers that class.

## Contract vectors

Exact observed cases from `tests/cli-contract.json`, one case per line. Expected JSON streams are objects; the CLI emits them compactly as one line plus LF. The `models` case is abbreviated here because its stdout is one long catalog line.

```json
{"args":["--version"],"exitCode":0,"stdout":{"backend":"onnxruntime","execution_provider":"cpu","protocol":1,"version":"$VERSION"},"stderr":""}
{"args":["devices","--json"],"exitCode":0,"stdout":{"detail":"this build has no audio playback subsystem; use output.mode \"file\"","devices":[],"playback_available":false,"protocol":1,"version":"$VERSION"},"stderr":""}
{"args":["synthesize","--request","-"],"stdin":"{\"protocol\":2,\"operation\":\"synthesize\",\"text\":\"x\",\"rate\":1.0,\"output\":{\"mode\":\"file\"}}","exitCode":1,"stdout":"","stderr":{"error":{"code":"protocol_mismatch","message":"unsupported protocol 2: this build speaks protocol 1"},"protocol":1}}
{"args":["synthesize","--request","-"],"stdin":"{\"protocol\":1,\"operation\":\"synthesize\",\"text\":\"\",\"rate\":1.0,\"output\":{\"mode\":\"file\",\"file\":\"/tmp/x.wav\"}}","exitCode":2,"stdout":"","stderr":{"error":{"code":"empty_text","message":"text must be non-empty and not whitespace only"},"protocol":1}}
{"args":["synthesize","--request","-"],"stdin":"{\"protocol\":1,\"operation\":\"synthesize\",\"text\":\"hi\",\"rate\":1.0,\"output\":{\"mode\":\"file\"}}","exitCode":2,"stdout":"","stderr":{"error":{"code":"invalid_argument","details":{"field":"output.file"},"message":"output.file is required for file and both modes"},"protocol":1}}
{"args":["models","--json","--cache-folder",".moss-probe-empty-cache-vector"],"exitCode":0,"stdout":"<one 3224-character catalog line, see tests/cli-contract.json>","stderr":""}
```

Two further vectors are pattern-matched because they contain OS-dependent text:

| Case | Exit | Expectation |
| --- | --- | --- |
| `voices --json --cache-folder .moss-probe-empty-cache-vector` | 1 | stderr matches `^\{"error":\{"code":"model_load_failed","details":\{"file":"[^"]*browser_poc_manifest\.json","source":"[^"]*"\},"message":"failed to read model metadata file"\},"protocol":1\}\n$` |
| `synthesize --request missing-request-probe.json` | 1 | stderr matches `^\{"error":\{"code":"io","details":\{"file":"missing-request-probe\.json","source":"[^"]* \(os error \d+\)"\},"message":"failed to read request file"\},"protocol":1\}\n$` |

The `models` stdout line is the full catalog: ten TTS files and six codec files with sizes, digests and `missing_files` lists. It is not reproduced here.

## Examples

```sh
moss-tts --version
moss-tts devices --json                           # declared-empty device list
moss-tts download-model                           # once per machine
moss-tts doctor --json                            # after the download
moss-tts synthesize --request /tmp/request.json
cat /tmp/request.json | moss-tts synthesize --request -   # stdin, explicit dash
moss-tts synthesize < /tmp/request.json                   # stdin, no flag
moss-tts models --json --cache-folder /Volumes/models/moss-tts/models
moss-tts encode-voice --request /tmp/encode.json
```

A minimal working request file:

```json
{"protocol":1,"request_id":"demo-1","operation":"synthesize","text":"Hello from 4D.","rate":1.0,"normalize_text":true,"voice":"default","sample_mode":"fixed","seed":1234,"output":{"mode":"file","file":"/tmp/hello.wav","overwrite":true}}
```

For the 4D-side API, option names, timeout defaults and result envelopes, see `Documentation/Classes/TTS.md`. For the process boundary, engine and cache design, see `Documentation/Architecture.md`.
