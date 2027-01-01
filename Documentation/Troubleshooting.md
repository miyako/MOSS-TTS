# MOSS-TTS Troubleshooting

Symptom, cause, check and fix for every failure the component and its bundled `moss-tts` executable actually produce, using the codes and messages in `cli/src/` and the 4D process adapter.

## Collect evidence first

A launched process always returns the raw outcome; the component does not discard it:

```json
{"ok":false,
 "stdout":"",
 "stderr":"{\"protocol\":1,\"error\":{\"code\":\"model_not_cached\",\"message\":\"TTS model is not fully cached\",\"details\":{\"missing_files\":[\"tokenizer.model\"],\"corrupt_files\":[],\"hint\":\"run: moss-tts download-model\"}}}\n",
 "exitCode":2,
 "error":{"code":"model_not_cached","message":"TTS model is not fully cached","details":{"missing_files":["tokenizer.model"],"corrupt_files":[],"hint":"run: moss-tts download-model"},"stderr":"..."}}
```

On a nonzero exit status `_run` parses the single JSON line on stderr and copies `code`, `message` and `details` into `error`, keeping `stderr` as well. Prelaunch failures (`missing_executable`, `launch_failed`, argument rejection inside the component) carry `ok:false` and `error` only; they do not invent an exit code.

CLI-level evidence from the bundled executable:

```sh
MOSS-TTS.4dbase/Contents/Resources/bin/macOS/moss-tts doctor --json
MOSS-TTS.4dbase/Contents/Resources/bin/macOS/moss-tts models --json
MOSS-TTS.4dbase/Contents/Resources/bin/macOS/moss-tts status
```

Success writes exactly one JSON line on stdout and nothing on stderr. Failure writes one JSON error line on stderr and an empty stdout:

```json
{"protocol":1,"error":{"code":"model_not_cached","message":"TTS model is not fully cached","details":{"missing_files":["moss_tts_prefill.onnx"]}}}
```

Exit status is 2 for caller errors and 1 for runtime failures. Do not read a 0 from `doctor` as health: it reports `"ok":false` inside its JSON and still exits 0.

## Exit status by code

| Codes | Status |
| --- | --- |
| `invalid_argument`, `invalid_arguments`, `empty_text`, `unsupported_option`, `unsupported_format`, `language_not_supported`, `voice_not_found`, `voice_profile_invalid`, `prompt_audio_not_found`, `prompt_audio_unsupported`, `prompt_audio_invalid`, `model_not_found`, `model_not_cached`, `output_file_error` | 2 (caller) |
| `protocol_mismatch`, `model_load_failed`, `backend_error`, `io`, `network_error`, `checksum_mismatch`, `internal_error` | 1 (runtime) |
| `missing_executable`, `unsupported_architecture`, `unsupported_platform`, `launch_failed`, `process_error`, `process_terminated`, `cli_error`, `invalid_protocol` | 4D-side, no CLI status |

`model_download_failed`, `normalization_failed`, `timeout`, `cancelled`, `audio_device_*`, `audio_backpressure`, `process_terminated`, `unsupported_platform`, `unsupported_architecture`, `missing_executable`, `launch_failed` and `invalid_protocol` exist in the code list but are never emitted by `cli/src/`; the 4D-side ones come from `_CLI.4dm` and `_Process.4dm`. A missing subcommand prints `invalid_arguments` ("expected a subcommand or --version") with status 2; an unknown subcommand or unknown flag is rejected by the argument parser with its own `error:` line on stderr, empty stdout and status 2.

## Symptom: `synthesize` fails with `model_not_cached`

**Cause.** `Engine::load_from_cache` found a missing or wrong-sized file in the TTS or codec cache folder before any graph was opened. The message is "TTS model is not fully cached" or "codec model is not fully cached", and `details` carries `missing_files`, `corrupt_files` and `hint`.

**Check.** `moss-tts models --json` lists both entries with `cached`, `missing_files` and `corrupt_files`; `moss-tts doctor --json` shows `model:<id>` checks with `"status":"missing"` and a per-model hint.

**Fix.** Run `moss-tts download-model` (optionally `--cache-folder`). The cache is `~/Library/Caches/moss-tts/models/OpenMOSS-Team/` on macOS and `%LOCALAPPDATA%\moss-tts\models\OpenMOSS-Team\` on Windows, or `--cache-folder` / `MOSS_TTS_CACHE` when set. The component passes `options.cacheFolder` through, so a synthesis call and a manual `download-model` must name the same folder.

## Symptom: `models --json` reports `corrupt_files`, but the file is present

**Cause.** `cache_state` compares file size only; it does not hash. A truncated copy, a `.part` leftover renamed by hand, or a file replaced by an HTML error page appears as `corrupt_files`.

**Check.** Compare the listed `files[].size` with the on-disk size, then re-run `moss-tts download-model`, which prints `corrupt   <repo>/<file>: re-downloading` for a size-correct but hash-mismatched file and `incomplete <repo>/<file>: re-downloading` for a wrong size.

**Fix.** Re-run `download-model`; it re-fetches only the affected files and verifies each against its pinned SHA-256. An interrupted download leaves only a `.part` file, which the next run overwrites, so `network_error` and `checksum_mismatch` are recoverable by retrying unless the URL itself no longer resolves.

## Symptom: `network_error` or `checksum_mismatch` during `download-model`

**Cause.** `network_error` covers a failed request, a non-200 status and a broken stream, with `details.url`. `checksum_mismatch` means "downloaded file size mismatch" or "downloaded model file failed SHA-256 verification"; the mismatched file is deleted before the error is returned.

**Check.** Read `details.url` and `details.status`; `status` names the HTTP status when the host answered. A 401 or 404 means the pinned revision or file name no longer resolves at `https://huggingface.co/<repo>/resolve/<revision>/<file>`.

**Fix.** Retry on a working network. Do not edit the pinned revisions or hashes in `cli/src/models.rs`; a genuine upstream change is a release decision, not a local workaround. See `Documentation/Models.md`.

## Symptom: `backend_error` "ONNX Runtime library not found beside the executable"

**Cause.** In a release build the CLI resolves `libonnxruntime.1.23.2.dylib` (macOS) or `onnxruntime.dll` (Windows) from its own directory only; when the file is absent it returns `backend_error` with `details.expected` and a `hint` instead of attempting a system search.

**Check.** List the executable's folder: `MOSS-TTS.4dbase/Contents/Resources/bin/macOS/` must contain `moss-tts` and `libonnxruntime.1.23.2.dylib` side by side. `moss-tts doctor --json` will not reveal this: its `runtime:onnxruntime` check is a declaration (`"library":"libonnxruntime beside executable"`), not a load.

**Fix.** Restore the library from the release asset or re-run `python3 scripts/ci_config.py assemble --root .` on a build host. Never place the library in a PATH directory or a system folder; that resolution path does not exist in a release build. Debug builds (`cargo run`) keep the default dynamic-link search instead.

## Symptom: `backend_error` "failed to load ONNX Runtime library"

**Cause.** The file exists beside the executable but the dynamic loader rejected it: wrong architecture slice, truncated copy, or a quarantine/code-signature problem on macOS. `details.source` carries the loader text.

**Check.** Confirm the file name is exactly `libonnxruntime.1.23.2.dylib` (the pinned version is part of the name) and that it was produced for the same architecture as the executable.

**Fix.** Re-copy the pinned library from the release asset. Do not rename a newer ONNX Runtime build to the pinned name; mixing versions produces load or graph failures rather than a fallback.

## Symptom: `missing_executable` from the component

**Cause.** `_CLI` resolves `/RESOURCES/bin/<platform>/<name>` and requires `moss-tts` (`.exe` on Windows) to exist. The error message is the resolved path, not a shell message.

**Check.** Confirm the file exists in the packaged `.4dbase`. Here `Resources/bin/` is generated by `scripts/ci_config.py assemble` and is gitignored, so a checkout that has only run the macOS build has no `Resources/bin/Windows/` folder at all and any Windows target reports `missing_executable`. Compare the path in the message with the expected one: `Resources/bin/macOS/moss-tts` or `Resources/bin/Windows/moss-tts.exe`.

**Fix.** Reinstall the component or reassemble its resources. There is no PATH fallback by design; adding the CLI to PATH does not help.

## Symptom: `unsupported_architecture` or `unsupported_platform`

**Cause.** The constructor target does not match the host. macOS accepts `""` or `"macOS-universal"`; Windows requires exactly `"Windows-x64"`. Other operating systems return `unsupported_platform` ("Only macOS and Windows are supported").

**Check.** Read the message: "macOS requires macOS-universal", "Explicit Windows-x64 selection is required; native Windows ARM64 is not supported", or "Only macOS and Windows are supported".

**Fix.** Pass `"macOS-universal"` or `"Windows-x64"` to `cs.Moss.TTS.new`. Native Windows ARM64 is not a supported target; do not retry it with a different spelling.

## Symptom: a locally built macOS component is blocked by Gatekeeper

**Cause.** Local builds are unsigned and unnotarized. The repository's signed release assets are notarized, but a locally assembled package is not, and macOS quarantine can block the unsigned executable.

**Check.** `xattr -l MOSS-TTS.4dbase/Contents/Resources/bin/macOS/moss-tts` shows a `com.apple.quarantine` attribute on a quarantined copy. A blocked executable never reaches the CLI, so there is no `error.code` from stderr: the process either dies without output (`Killed: 9`, `exitCode` Null, hence `process_terminated`) or the component reports `launch_failed`/`process_error`.

**Fix.** Use the signed release asset for deployed applications. For a local build on your own machine, clear the attribute on your own copy (`xattr -d com.apple.quarantine <path>`) or rebuild it locally so it was never quarantined. Do not add a runtime trust bypass to the component; per `AGENTS.md` the pipeline treats signing as the supported path.

## Symptom: `process_terminated` "Process did not exit normally (including timeout)"

**Cause.** The system worker ended without an exit status. The usual cause is the 4D timeout: `_Process` uses 30 seconds unless the caller passes a value in 1..3600, and `TTS.synthesize` passes `options.timeout` (default 300).

**Check.** Compare the returned `exitCode` (Null on timeout) with the wall-clock time of the call. A value above 3600 or below 1 is silently ignored and the 30 second default applies, so `"timeout"; 5000` is 30 seconds.

**Fix.** Pass a timeout inside 1..3600 that matches the text length. Long text is chunked and each chunk costs several inference passes; a few hundred seconds is normal for long documents.

## Symptom: `invalid_arguments` "request is not a valid protocol-v1 synthesis request"

**Cause.** The request JSON could not be deserialized. Unknown fields are rejected (`deny_unknown_fields`), `protocol`, `operation`, `text`, `rate` and `output` are required, and `output.mode` must be one of `"file"`, `"device"`, `"both"`. `details.parse_error` names the offending field, for example "unknown field `speed`".

**Check.** Look at `details.parse_error`. A component-side cause is a hand-built request or a modified `TTS.4dm`; the class itself always writes `protocol`, `operation`, `text`, `rate` (1.0), `normalize_text` and `output`.

**Fix.** Use the documented schema in `Documentation/Classes/TTS.md` and `Documentation/CLI.md`. Remove unknown keys; adding `"speed"` or `"pitch"` is rejected, not ignored.

## Symptom: `invalid_argument` or `unsupported_option` for a specific option value

**Cause.** Protocol v1 validates each fixed-value field and rejects everything else:

| Field | Accepted | Code |
| --- | --- | --- |
| `rate` | `1.0` only | `unsupported_option` |
| `execution_provider` | `"cpu"` only | `unsupported_option` |
| `quantization` | `"auto"` only | `unsupported_option` |
| `operation` | `"synthesize"` | `unsupported_option` |
| `output.mode` | `"file"` (`device`/`both` rejected) | `unsupported_option` |
| `prompt_text` | empty only | `unsupported_option` |
| `threads` | 0..1024 | `invalid_argument` |
| `max_new_frames` | 1..3750 | `invalid_argument` |
| `chunk_token_budget` | 1..375 | `invalid_argument` |
| `text` with NUL, `voice` with `prompt_audio`, `output.file` NUL, directory or existing file without overwrite | rejected | `invalid_argument` |

**Check.** Every rejection carries `details.field` and usually `details.value`, for example "threads must be 0 (automatic) or a small positive integer, got 2048".

**Fix.** Use the accepted value. There is no way to raise `chunk_token_budget` above 375 or `max_new_frames` above 3750 in this build.

## Symptom: `language_not_supported`

**Cause.** `language` must be `"auto"` or one of the 19 verified codes: `zh`, `en`, `de`, `es`, `fr`, `ja`, `it`, `hu`, `ko`, `ru`, `fa`, `ar`, `pl`, `pt`, `cs`, `da`, `sv`, `el`, `tr`. The message is "language ... is not in the verified allow-list".

**Check.** Re-read `details.value`. Region variants (`en-US`), upper case (`JA`) and language names ("Japanese") are all rejected.

**Fix.** Pass one of the two-letter codes or omit the option entirely. Omitting it is the safe choice: the field is validated and carried in the request, and nothing else in this build depends on its value.

## Symptom: `empty_text` or "no speakable text remains after preparation"

**Cause.** `empty_text` means `text` was empty or whitespace only. "no speakable text remains after preparation" (`invalid_arguments`) means normalization plus chunking produced no chunks, for example text made only of Markdown markers, brackets or other characters removed by the normalizer.

**Check.** Re-run with `"normalizeText"; False` to see whether the raw text survives chunking.

**Fix.** Send text that contains at least one spoken word or sentence after cleanup, or disable normalization. A nonempty `text` that is only punctuation is still unreadable.

## Symptom: `invalid_argument` "output.file already exists and overwrite is false"

**Cause.** Validation checks the output path before the engine loads, so an existing file is rejected as a caller error (status 2, code `invalid_argument`, `details.field` = `output.file`). The later `output_file_error` path is for write failures, not for this case.

**Check.** Other `output.file` rejections use the same code with `details.field` = `output.file`: "output.file is required for file and both modes" when the path is missing, "output.file points to an existing directory" when it names a folder, and "output.file must not contain NUL characters".

**Fix.** Pass `"overwrite"; True` or choose a new path. The component default is `False`, so a repeated test with a fixed path fails on the second run.

## Symptom: `output_file_error`

**Cause.** The WAV could not be created, written or finalized: "failed to create output directory", "failed to create WAV file", "failed to write WAV data", or "no audio channels to write". `details.file` and `details.source` carry the path and the operating-system message.

**Check.** Confirm the parent folder exists or can be created, that the process user may write there, and that nothing else holds the file open.

**Fix.** Write to a folder the 4D user owns, for example the desktop or a temporary folder, and avoid network volumes that reject `create_dir_all` or rename. Then retry with `overwrite` if the file was created partially.

## Symptom: `io` "failed to create model cache directory" or "failed to read request file"

**Cause.** `io` covers every file-system failure outside the WAV writer: an unreadable request file, an unwritable cache folder, a partial-download file that cannot be created or renamed. `details.file` (or `details.folder`) names the path.

**Check.** Test the same path with the same user. A cache folder under another account's home, a read-only shared volume, or a full disk produces this code. `details.folder` on "failed to create model cache directory" is the `<cache>/<owner>/<repo>` directory, not the cache root.

**Fix.** Use a writable `cacheFolder` and a readable request folder. `MOSS_TTS_CACHE` must be set when the CLI cannot derive a cache folder at all, which otherwise returns `io` "cannot determine a cache folder: set MOSS_TTS_CACHE".

## Symptom: a relative path lands inside the component's `bin` folder

**Cause.** `_Process` launches the executable with `currentDirectory` set to the executable's parent, so a relative path in a request resolves against `Resources/bin/<platform>/`, not against the host project or the user's home.

**Check.** A relative `outputFile` or `cacheFolder` produces a WAV or a cache inside the component package, or an `io`/`output_file_error` mentioning a path under `Resources/bin/`.

**Fix.** Pass absolute paths. On macOS use a POSIX path (`File(...; fk posix path).path` or a plain `/Users/...` string); on Windows use the platform path. Never mix the two: a Windows-style path on macOS is a relative-looking name, and a POSIX path on Windows resolves relative to the current drive.

## Symptom: `prompt_audio_not_found` or `prompt_audio_unsupported` during voice enrollment

**Cause.** `encode-voice` reads the reference file first and reports `prompt_audio_not_found` ("failed to read prompt audio file") when it cannot. `prompt_audio_unsupported` ("failed to read WAV file") means the file exists but is not a readable WAV; sample decoding failures report "failed to read float samples" or "failed to read int samples".

**Check.** Only WAV is accepted. A `.mp3`, `.m4a` or a renamed container fails in the WAV reader. Confirm the path in `details.file` and whether the file is readable by the 4D user.

**Fix.** Convert the recording to WAV (PCM) before enrollment and pass an absolute path. In `synthesize` the same reference path is read through the same reader, so a missing file there surfaces as `prompt_audio_unsupported` rather than `prompt_audio_not_found`.

## Symptom: `prompt_audio_invalid` "reference audio is empty"

**Cause.** The WAV parsed but contained no frames, or the decoded channel data was empty.

**Check.** Inspect the file's duration and channel count in any audio editor. A zero-length or header-only WAV reaches this code; a structurally broken file reports `prompt_audio_unsupported` instead.

**Fix.** Re-export a real recording. Channel conversion and resampling to the codec rate are automatic, so mono and non-48 kHz input is acceptable as long as there is audio in the file.

## Symptom: `voice_not_found` or `voice_profile_invalid`

**Cause.** For an unknown name `resolve_builtin_voice` fails with `voice_not_found` and `details.known` lists the built-in voices from the cached manifest; the enrolled profile is only consulted after that. `voice_profile_invalid` means a profile file was found but is not a protocol-v1 profile, has no prompt codes, has unparseable `prompt_audio_codes`, or records a different `codec_revision` than the pinned codec.

**Check.** `moss-tts voices --json` lists `builtin` and `enrolled` names plus `profiles_dir`. An entry with `"invalid": true` names a profile file that cannot be parsed.

**Fix.** Use a name from `voices --json`. Re-enroll a profile after a codec model change: a profile created against another codec revision is rejected with `details.profile_codec_revision` and `details.codec_revision`. Profile names are limited to 1..63 ASCII letters, digits, `-` and `_`, not starting with `-`.

## Symptom: the 4D interface freezes during a long synthesis

**Cause.** Every component method is synchronous: the host process waits inside `4D.SystemWorker.wait()` until the CLI exits. Long text, several seconds per chunk and a 300 second default timeout all block the calling process.

**Check.** The call returns only when the process ends; `exitCode` is 0 and `value.status` is `"completed"` on success.

**Fix.** Call `synthesize` from a worker process (`CALL WORKER`) and keep the main interface free. Do not lower the timeout to "unfreeze" the UI; that converts the wait into `process_terminated` and loses the result.

## Symptom: `launch_failed`, `process_error` or `cli_error` from the component

**Cause.** `launch_failed` means `4D.SystemWorker.new` returned Null and `details` holds the captured 4D errors. `process_error` means the worker reported `errors` during execution. `cli_error` means a nonzero exit status with no parseable stderr error object, so `error.message` is the raw stderr text.

**Check.** Read `details` (an array of 4D errors) first, then `stderr`. A `cli_error` with a Rust panic message instead of a JSON line indicates a crash, not a rejected request.

**Fix.** Fix the launch condition (missing execute permission on the copied binary, a path that does not exist, a policy block) rather than retrying. `invalid_protocol` means stdout was not a JSON object or its numeric `protocol` was not 1: reinstall the component so the class and executable versions match.

## Symptom: Windows runtime questions

The repository does not state a Visual C++ redistributable requirement. The Rust runtime is statically linked, so the only sidecar file shipped beside `moss-tts.exe` is `onnxruntime.dll`, and `Resources/bin/Windows/` contains exactly `moss-tts.exe` and `onnxruntime.dll`. Windows DLL and runtime dependencies are not inspected locally by the acceptance pipeline; native Windows review is a separate check. If Windows fails to start the executable, verify that both files are present, that the component is installed for the `Windows-x64` target and that quoting round-trips work with real 4D; do not add a redistributable installer speculatively.

## Related documents

`Documentation/Architecture.md` covers the pipeline, `Documentation/CLI.md` the command and request reference, `Documentation/Models.md` the model pair and cache layout, `Documentation/Classes/TTS.md` the 4D API and result envelope, and `Documentation/VoiceCloning.md` reference recordings and profiles.
