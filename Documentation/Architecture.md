# MOSS-TTS Architecture

How the `MOSS-TTS` component, its bundled `moss-tts` executable and the pinned ONNX model pair produce a 48 kHz WAV from text.

## Component over CLI, not a plug-in

`MOSS-TTS` is a CLI-backed 4D component. Nothing in this repository builds or ships a native 4D plug-in (`.4DX`), and installing the component never satisfies a host's plug-in installation requirement, because no plug-in is involved.

| Layer | Location | Responsibility |
| --- | --- | --- |
| Feature class | `component/MOSS-TTS/Project/Sources/Classes/TTS.4dm` | Builds the protocol request, owns the user-facing options and timeout, decodes responses |
| Process adapter | `_CLI.4dm`, `_Process.4dm` | Resolves the bundled executable, quotes arguments, launches `4D.SystemWorker`, maps failures |
| Executable | `Resources/bin/<platform>/moss-tts` | All parsing, validation, tokenization, inference and WAV writing |
| Model pair | user cache folder | ONNX graphs, tokenizer, manifests, values |

4D never executes inference, never touches ONNX Runtime and never calls `PLAY`. ONNX Runtime is a native library, but it is a sidecar shared library loaded by the executable, not a 4D plug-in: nothing is registered with the 4D SDK (see the packaging section).

The class namespace is configured independently of the repository name: the host writes `cs.Moss.TTS`, component-internal code writes `cs.TTS`. See `Documentation/Classes/TTS.md` for the public API and `Documentation/CLI.md` for the executable reference.

## Request to WAV flow

```text
4D host: cs.Moss.TTS.synthesize(options)
  |
  1. TTS.4dm validates options.text / options.outputFile and builds
     {protocol:1, operation:"synthesize", text, rate:1.0, normalize_text, output:{mode:"file", ...}}
  |
  2. request file: <requestFolder>moss-tts-request-<uuid>.json   (JSON Stringify)
  |
  3. _CLI.execute(["synthesize","--request",<file>,(--cache-folder <dir>)], timeout)
       - executable name must match ^[a-z][a-z0-9-]{0,62}$ (a basename, never a path)
       - macOS: target must be "" or "macOS-universal"  -> Resources/bin/macOS/moss-tts
       - Windows: target must be "Windows-x64"          -> Resources/bin/Windows/moss-tts.exe
  |
  4. _Process: quote each argument, join into one command Text (no shell),
     4D.SystemWorker.new(command; {dataType:"text", encoding:"UTF-8",
       hideWindow:true, timeout:<s>, currentDirectory:<executable parent>}),
     closeInput() then wait()
  |
  5. CLI: read request -> validate -> load engine from cache -> resolve voice
     -> chunk text -> per chunk: tokenize, prefill, autoregressive frames,
     codec decode -> WAV file; stdout gets exactly one JSON line
  |
  6. _run: on exit status 0 parse stdout, require numeric protocol == 1, return
     {ok:true, stdout, stderr, exitCode:0, value:{...}}; on failure adopt the
     stderr JSON error object into result.error {code, message, details, stderr}
  |
  7. TTS.4dm deletes the request file (also after a failed write or run)
```

Timeouts are finite everywhere. `_Process` uses 30 s unless a caller passes 1..3600; `TTS` uses 30 s for `version`, 60 s for `models`/`voices`, 120 s for `doctor` and `options.timeout` (default 300) for `synthesize`. A missing or unparseable `exitCode` is treated as `process_terminated`, never as success. No response is ever inferred from stderr alone: a nonempty stderr with status 0 is still a success envelope.

Paths are passed as JSON data, never as shell words. The request file keeps long text and user paths out of the command line; the command line carries only `synthesize`, a flag and a path.

## Model roles

Two pinned repositories form one logical model pair. File names come from `tts_browser_onnx_meta.json`, `codec_browser_onnx_meta.json` and `browser_poc_manifest.json`; the CLI does not guess graph names.

| Role | Files (`cli/src/models.rs`) | Use |
| --- | --- | --- |
| Prefill | `moss_tts_prefill.onnx` | One pass over the whole prompt + text rows; emits `global_hidden` and the `present_*` KV tensors |
| Global decoder step | `moss_tts_decode_step.onnx` | One call per generated frame; consumes `past_*` plus `past_valid_lengths`, returns the updated cache |
| Local decoder (fixed) | `moss_tts_local_fixed_sampled_frame.onnx` | Samples a frame inside the graph for `sample_mode:"fixed"` and decides continuation |
| Local decoder (host sampling) | `moss_tts_local_cached_step.onnx` | Per-token logits for `sample_mode:"full"` and `"greedy"` |
| Codec encoder | `moss_audio_tokenizer_encode.onnx` | Reference waveform `[1,2,T]` -> audio code rows (`prompt_audio`, `encode-voice`) |
| Codec decoder | `moss_audio_tokenizer_decode_full.onnx` | Code rows -> waveform `[1,channels,S]` |
| Tokenizer | `tokenizer.model` | SentencePiece BPE, loaded from the TTS folder |
| Metadata | two meta JSON files + `browser_poc_manifest.json` | Graph I/O names, generation defaults, prompt templates, built-in voices |

Two cached files are not loaded by the current engine: `moss_tts_local_decoder.onnx` (the sampling-mode graphs above are used instead) and `moss_audio_tokenizer_decode_step.onnx` (only `encode` and `decode_full` are opened). They are still required by the cache check and hash-verified at download.

`moss_tts_global_shared.data` (about 440 MB), `moss_tts_local_shared.data` (about 230 MB), `moss_audio_tokenizer_encode.data` and `moss_audio_tokenizer_decode_shared.data` are ONNX external-data blobs, not separate sessions. The CLI verifies them and leaves them in the model folder; which blob a graph resolves is declared inside the ONNX file, not by the CLI.

## Autoregressive decode and codec decode

Rows are `n_vq + 1` wide: column 0 is a text or slot token, columns 1..n_vq carry audio codes.

1. Row assembly: prompt prefix tokens, an `audio_start` row, one row per reference-audio frame (column 0 = the user audio slot, columns 1.. = codes), then `audio_end`, the after-reference template tokens, the chunk's text tokens, the assistant prefix and a second `audio_start`.
2. Prefill runs once per chunk over `[1, rows, n_vq+1]` with an all-ones attention mask. `global_hidden` is reduced to its last position; every `present_*` output is renamed to `past_*`.
3. Each iteration produces one frame of `n_vq` tokens (see sampling below). If the graph (fixed mode) or the assistant-slot decision (full/greedy) says stop, the loop ends.
4. The frame is written into a new row whose column 0 is the assistant slot token, then fed to the decode-step graph with `past_valid_lengths`. The returned hidden state and cache replace the previous ones and `past_valid_lengths` grows by one.
5. The loop is bounded by `max_new_frames` (default 375, maximum 3750) per chunk.
6. Codec decode batches all frames of the chunk as `audio_codes` `[1, frames, num_quantizers]` plus `audio_code_lengths`, and slices the channel-major `audio` output by `audio_lengths`.

Chunks are concatenated in order. Between chunks the CLI inserts silence: 0.40 s when the finished chunk has 4 or fewer whitespace-separated words, otherwise 0.24 s. The pause length is computed from the codec sample rate and written as zero samples.

## Text frontend: normalization, chunking, tokenization

Order of operations in `command_synthesize`:

1. `normalize_text` (protocol key) selects the robust normalizer. Its output is a documented subset of the upstream Python normalizer: line/markdown cleanup, terminal punctuation, URL/email/mention/file-name protection, bracket-to-quote conversion, arrow and dash handling, repeated-punctuation collapse, and CJK/Latin spacing rules. Semantic number/unit/date verbalization from upstream WeTextProcessing is intentionally absent; the CLI does not claim it.
2. The chunker prepares the text for sentence splitting (newlines become spaces, a CJK text gets a trailing U+3002 full stop, a Latin text gets an initial capital, a trailing `.` and 8 leading spaces when it has fewer than 5 words), splits on sentence punctuation first, clauses second, and token budget last.
3. Each chunk is tokenized with the pinned `tokenizer.model` (SentencePiece: normalize, then deterministic greedy BPE merging; unknown pieces fall back to `<0xNN>` byte pieces when the model provides them).
4. Chunking is token-budget based, not byte based: `chunk_token_budget` defaults to 75 with a maximum of 375. When every candidate merges back into a single chunk, the chunk text returned in the response is the trimmed input, not the sentence-prepared variant.

`language` is validated against a 19-code allow-list (`zh`, `en`, `de`, `es`, `fr`, `ja`, `it`, `hu`, `ko`, `ru`, `fa`, `ar`, `pl`, `pt`, `cs`, `da`, `sv`, `el`, `tr`) plus `auto`, and then not used by the engine: it is a hint only, and the current decode path has no language conditioning input.

## Sampling modes and seeded determinism

| Mode | Who samples | Graphs used |
| --- | --- | --- |
| `fixed` (default) | The ONNX graph | `local_fixed_sampled_frame` + `decode_step` |
| `full` | The CLI, drawing from the seeded RNG | `local_cached_step` + `decode_step` |
| `greedy` | Nobody: argmax over the candidate scores | `local_cached_step` + `decode_step` |

In `fixed` mode the CLI supplies `assistant_random_u` and `n_vq` `audio_random_u` values clamped below 1.0, plus a per-codebook "already seen" mask built from earlier frames of the same chunk. Continuation is read from the graph's `should_continue` output.

In `full` mode the CLI applies the manifest's `generation_defaults` (text temperature 1.0, top-p 1.0, top-k 50; audio temperature 0.8, top-p 0.95, top-k 25, repetition penalty 1.2), with the same values as fallbacks when a field is missing. `greedy` uses the same graphs with sampling disabled.

The request field `sample_mode` overrides the manifest default (which is only read as a fallback), and the protocol default is `fixed`.

The RNG is a numpy-compatible `SeedSequence` + `PCG64` implementation (`cli/src/rng.rs`); `random()` matches `numpy.random.default_rng(seed).random()`, validated in a unit test for seeds 0, 42, 1234, 987654321 and 18446744073709551615. `seed` is an i64 defaulting to 1234 and is cast to u64, so negative seeds map to their two's-complement pattern. One RNG stream is created per request and shared by all chunks, so identical text, seed, models and chunk boundaries reproduce identical frames; changing the chunk budget changes every draw after the first chunk.

## Threading and limits

| Knob | Default | Accepted | Effect |
| --- | --- | --- | --- |
| `threads` | 0 | 0..1024 | ONNX Runtime intra-op threads per session = `max(threads, 1)`; inter-op threads are always 1 |
| `max_new_frames` | 375 | 1..3750 | Frame budget per chunk |
| `chunk_token_budget` | 75 | 1..375 | Tokens per chunk |
| `rate` | required, must equal 1.0 | 1.0 only | No time scaling |
| `execution_provider` | absent | `cpu` only | CPU only |
| `quantization` | absent | `auto` only | No selection |

`threads: 0` does not probe the machine; it collapses to a single intra-op thread, even though validation messages describe 0 as automatic. Every session is created with graph optimization level 3. The ONNX Runtime environment is initialized once per process.

## Cache layout and integrity

```text
<cache-root>/OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX/<file>
<cache-root>/OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX/<file>
<cache-root>/profiles/<name>.json          # enrolled voices from encode-voice
```

`<cache-root>` resolution order: `--cache-folder` (or the component's `cacheFolder`), then `MOSS_TTS_CACHE` when non-blank, then the platform default `moss-tts/models` under `~/Library/Caches` (macOS), `%LOCALAPPDATA%` or `~/AppData/Local` (Windows), `XDG_CACHE_HOME` or `~/.cache` (other unix). The environment variable supplies the root itself, not the `moss-tts/models` suffix. Both halves must be complete before synthesis: otherwise the CLI fails with `model_not_cached` and lists missing and corrupt files. See `Documentation/CLI.md` for the full resolution rules and response shapes.

Integrity has two tiers:

- Presence and size. `cache_state` compares each pinned file's `metadata().len()` against the recorded size and classifies a mismatch as corrupt. This is the check used by `models`, `doctor` and every synthesis start. It does not hash.
- Content. `download-model` streams each file to a `.part` file, rejects a size mismatch, renames it into place and verifies SHA-256 against the pinned digest; on mismatch it deletes the file and fails with `checksum_mismatch`. An existing file is re-used only when its size and SHA-256 both match. Progress lines go to stderr; the JSON summary goes to stdout.

Model revisions are pinned in code (`cli/src/models.rs`), so two installations of the same CLI version resolve the same Hugging Face revisions.

## Packaging and signing boundary

| Artifact | Contents |
| --- | --- |
| Component ZIP | Compiled `MOSS-TTS.4dbase`, CLI + ONNX Runtime under `Resources/bin/`, licenses, icons; class sources stripped |
| `moss-tts-cli-macos-universal.zip` | Universal CLI + `libonnxruntime.1.23.2.dylib` |
| `moss-tts-cli-windows-x64.zip` | `moss-tts.exe` + `onnxruntime.dll` |
| `moss-tts-cli-windows-arm.zip` | Same layout for Windows ARM64 (standalone CLI only) |

Build and assembly rules that matter for this architecture:

- Three native targets feed the component: `macos-x64`, `macos-arm64`, `windows-x64`. Each build produces a `build-manifest.json` binding the source commit and the binary SHA-256; assembly refuses mismatched or stale inputs. `windows-arm64` exists only for the standalone asset and is rejected by `_CLI` at runtime.
- The macOS executable is produced with `lipo -create` from the two macOS slices and verified one architecture per call (`-verify_arch x86_64`, then `-verify_arch arm64`).
- The Rust standard library is statically linked and the `ort` crate is built with `load-dynamic`, so the only sidecar is the ONNX Runtime library, pinned to 1.23.2 in `package.json` with per-archive SHA-256 and extracted member-by-member. The executable looks for `libonnxruntime.1.23.2.dylib` (macOS), `onnxruntime.dll` (Windows) or `libonnxruntime.so.1` (other unix) in its own directory first. A release build fails with `backend_error` when it is absent; a debug build falls back to the loader search path.
- `release-policy.json` currently lists `"*"` for both `apple_notarized_versions` and `windows_authenticode_versions`, so every release version is opted into Apple signing with notarization and into central Windows Authenticode for `Resources/bin/Windows/moss-tts.exe`. macOS signing covers the universal CLI and native libraries, notarizes a DMG, requires an `Accepted` notarization result, staples it and rebuilds the ZIP from the mounted DMG; the ZIP itself is not stapled. Signing never creates a new executable for 4D to load: the compiled component and the packaged CLI are the same build inputs.

## What this document cannot verify

These limits are properties of the code and of what was actually exercised, not open questions.

- No build, test or host run was performed to produce this document. Every statement here is derived from source; nothing here is execution evidence.
- `doctor` reports `runtime:onnxruntime` with `ok:true` unconditionally. It is a declaration, not a load test; only a synthesis attempt actually initializes ONNX Runtime.
- The cache check is size-based. A file with the right name and size but wrong bytes is reported as cached, and only `download-model` re-hashes it.
- `threads: 0` maps to one intra-op thread. The code does not implement automatic thread detection.
- Determinism is established for RNG draws only. Bitwise-identical audio across machines, ONNX Runtime versions or thread counts is not promised, because reduction order and floating-point behaviour are outside this code.
- 48000 Hz is not hard-coded in the CLI. The rate and channel count come from `codec_browser_onnx_meta.json`; the repository documents the pinned model as 48 kHz stereo.
- `language`, a local-directory `model`/`codec_model`, `partial_file_policy`, `--offline` and the `--model`/`--codec-model` flags of `synthesize` are accepted without changing behaviour.
- The number and names of built-in voices come from the downloaded `browser_poc_manifest.json`; they are not fixed in this repository.
- `serve`, audio-device playback (`output.mode` `device` or `both`) and `rate` other than 1.0 are unsupported and fail with `unsupported_option`.
- `README.md` diverges from the code in three places: its synthesis `value` example includes a `version` field the CLI never emits, it names `voices/` for enrolled profiles where the code uses `profiles/`, and its command table lists `status --cache-folder`, which `status` does not accept.
- Argument-parse failures are handled by the argument parser before any command dispatch. Their exact wording is not pinned by `tests/cli-contract.json`, which contains only post-parse vectors.

For the exact command surface, schemas and observed vectors, read `Documentation/CLI.md`. For the 4D API, read `Documentation/Classes/TTS.md`. For design intent and acceptance gates, read `DESIGN.md` and `AGENTS.md`.
