# MOSS-TTS-Nano for 4D
## Consolidated Developer Design & Implementation Specification

**Component:** `MossTTS.4dbase`  
**Public 4D class:** `cs.Moss.TTS`  
**Native executable:** `moss-tts` (`moss-tts.exe` on Windows)  
**Inference backend:** ONNX Runtime, Rust implementation  
**Default TTS model:** `OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX`  
**Default codec model:** `OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX`  
**Compatibility target:** `miyako/Phonon`, `DESIGN.md`, protocol version 1  
**Target platforms:** macOS universal (Apple Silicon + Intel), Windows x64  
**Status:** Engineering specification. All upstream graph contracts, model revisions, model terms, and runtime behavior must be verified and pinned before release.

---

# 1. Executive summary

Build a production-quality 4D component that provides local text-to-speech using MOSS-TTS-Nano and its companion MOSS-Audio-Tokenizer-Nano. The component is a CLI-backed 4D component, not a native 4D plug-in. The 4D host communicates with a small stable class API; a native Rust executable owns model inference, token generation, audio decoding, streaming, WAV writing, and audio-device playback.

The component must:

1. Generate WAV files from text.
2. Play synthesized speech through a selected local audio output device.
3. Play and record the same generated audio simultaneously.
4. Support built-in voices and reference-audio voice cloning.
5. Support the languages verified by the pinned model release.
6. Support long text through bounded, model-aware chunking.
7. Expose asynchronous jobs, progress, completion, errors, and cancellation.
8. Cache and validate the complete TTS + codec model pair; support explicit offline use.
9. Provide a persistent worker so model sessions remain loaded between requests.
10. Preserve Phonon's CLI, JSON request, JSON Lines event, lifecycle, and 4D API conventions wherever semantics genuinely match.
11. Run without Python, PyTorch, pip, conda, or an external media player at installation or runtime.

**Non-negotiable product properties:** no Python runtime; true incremental playback; one inference stream feeding both playback and file output; stable machine-readable protocol; bounded memory; safe cancellation; no silent fallback for unsupported options, voices, languages, model formats, or execution providers.

# 2. Consolidated design decisions

The six proposals agree on the overall architecture. This section resolves differences so implementation does not inherit contradictory options.

| Topic | Decision |
|---|---|
| Native language | Rust |
| Executable | `moss-tts` |
| Public class | `cs.Moss.TTS` |
| Model runtime | ONNX Runtime through its C API / Rust binding |
| Default inference | CPU |
| Model assets | Separate TTS ONNX model and audio-tokenizer ONNX model |
| Default backend | Persistent `serve` worker |
| One-shot backend | Supported for diagnostics and file generation |
| Control/events | JSON Lines over stdin/stdout |
| Audio transport | Internal Rust PCM stream; never base64 PCM in JSONL |
| Audio ownership | Native process, using CPAL |
| Output modes | `file`, `device`, `both` |
| Canonical audio | Expected 48 kHz stereo float32; verify from pinned codec metadata at load time |
| WAV v1 | PCM16, 48 kHz, stereo; optional mono output |
| Voice cloning | Reference WAV encoded by companion audio tokenizer; optional reusable local voice profile |
| Speaking rate | Only `1.0` in v1; reject other values |
| Quantization | `auto` only until graph variants are verified |
| Normalization | Structural normalization plus documented language-specific subset; do not claim full WeTextProcessing parity without tests |
| Licensing | Do not redistribute or bundle model weights until exact pinned model terms are reviewed |
| Platform v1 | macOS universal and Windows x64 |

Where proposals conflict, the policy is to choose explicit validation over surprising precedence. For example, callers must not supply both a named voice and reference audio in the same request; return `invalid_argument` rather than silently choosing one. The public API may retain Phonon-compatible fields that are not supported by MOSS, but unsupported values must fail with `unsupported_option`, never be ignored.

# 3. Scope and non-goals

## 3.1 Version 1.0 scope

- MOSS-TTS-Nano ONNX inference plus MOSS-Audio-Tokenizer-Nano ONNX.
- CPU execution on macOS universal and Windows x64.
- Built-in voice discovery from the pinned manifest.
- One-off voice cloning from a local WAV reference.
- Optional voice-profile enrollment, listing, reuse, and deletion.
- Verified language-code validation.
- Text preparation, normalization subset, sentence/clause chunking.
- Incremental codec decoding and true streaming playback.
- WAV file output, device playback, and simultaneous playback + recording.
- Async jobs, progress, cancellation, and persistent worker.
- Model-pair download, integrity validation, cache inspection, and offline mode.
- Phonon-compatible CLI commands and protocol shape.
- 4D public API and automated tests.

## 3.2 Explicitly out of scope for v1

- Python or PyTorch as a runtime dependency.
- MP3/Opus output.
- Arbitrary reference formats beyond WAV.
- Native speaking-rate control or post-processing time stretch.
- Guaranteed SSML, emotion/style controls, phoneme injection, pronunciation dictionaries, or duration control.
- CUDA, CoreML, Metal, or other acceleration as a release requirement.
- Multiple simultaneous playback streams or mixing.
- Automatic voice enrollment during ordinary synthesis.
- Silent CPU fallback when a requested accelerator is unavailable.

# 4. Architecture

## 4.1 System overview

```text
4D host database
  |
  +-- cs.Moss.TTS
        |
        +-- _CLI / _Process
        |     |
        |     +-- 4D.SystemWorker
        |            |
        |            +-- Resources/bin/<platform>/moss-tts
        |                    |
        |                    +-- Request validation / job scheduler
        |                    +-- Text frontend
        |                    |      +-- structural preparation
        |                    |      +-- normalization
        |                    |      +-- SentencePiece tokenizer
        |                    |      +-- bounded chunker
        |                    |
        |                    +-- Voice resolver
        |                    |      +-- manifest built-ins
        |                    |      +-- reference WAV encoder
        |                    |      +-- local voice profiles
        |                    |
        |                    +-- ONNX Runtime sessions
        |                    |      +-- TTS prefill / decode / sampling
        |                    |      +-- audio-tokenizer encode / decode
        |                    |
        |                    +-- PCM distributor
        |                           +-- WAV writer
        |                           +-- bounded playback queue -> CPAL
        |
        +-- _Job / _WorkerController
        +-- model-pair and voice-profile management
```

The native process owns all inference and audio output. Do not use 4D's `PLAY` command or an external player for primary synthesis playback. A 4D playback helper may exist only as an optional utility for an already-existing audio file.

## 4.2 Why ONNX Runtime and a native implementation

The published ONNX graphs are the deployment target. The upstream Python implementation is useful as a behavioral oracle and validation tool, but it is not the product runtime.

A Python wrapper is not acceptable because it introduces Python environment management and the upstream ONNX runtime path may still depend on Python packages such as torch, torchaudio, SentencePiece, and WeTextProcessing/pynini. The native implementation must replace the orchestration and preprocessing needed by the model.

The Rust engine must reproduce the upstream inference sequence:

1. Load and validate TTS and codec model assets.
2. Resolve built-in or reference-audio voice conditioning.
3. Prepare and normalize input text.
4. Tokenize text with the pinned SentencePiece model.
5. Split long text into model-safe chunks.
6. Run TTS prefill.
7. Run autoregressive token generation with the correct cached state and sampling behavior.
8. Decode audio tokens through the companion codec.
9. Stream decoded PCM into the PCM distributor.
10. Emit lifecycle/progress events and finalize destinations.

Do not assume that one generated token maps to one independently playable audio frame. The codec may require temporal context, frame budgets, overlap, cache state, or a particular flush sequence. Reproduce the exact upstream incremental decoding algorithm before claiming streaming support.

## 4.3 Backend modes

Implement two modes behind one public 4D API.

**Persistent worker (`serve`, recommended default)**

- Starts one long-lived `moss-tts serve` process.
- Loads the TTS and codec sessions once.
- Accepts multiple JSONL requests over stdin.
- Emits JSONL events over stdout.
- Supports cancellation and status by job ID.
- Reuses loaded model sessions between jobs.
- Default concurrency: one active synthesis per worker, with additional jobs queued.

**One-shot (`synthesize`)**

- Starts a process for one request.
- Loads models, synthesizes, exits.
- Useful for diagnostics, deterministic file generation, and simpler debugging.
- Pays model-load cost per invocation.

Control and events use JSONL. Continuous PCM remains inside the native process. Do not serialize PCM as base64 into JSONL. If the 4D worker transport requires a separate binary channel, use a dedicated pipe/file descriptor or a strictly loopback-only authenticated IPC channel. Never expose an unauthenticated network listener.

## 4.4 Technology stack

| Layer | Required / preferred |
|---|---|
| 4D component | `4d-component-template` conventions |
| Process integration | `4D.SystemWorker` |
| Native language | Rust |
| ONNX inference | ONNX Runtime, pinned version |
| Rust ONNX binding | `ort` or direct ONNX Runtime C API; pin and test |
| Audio output | CPAL |
| WAV encoding | `hound` or equivalent |
| Audio input decode | WAV reader; later `symphonia` if more formats are added |
| Resampling | Maintained Rust resampler |
| CLI parsing | `clap` |
| Protocol | `serde`, `serde_json` |
| SentencePiece | Native Rust/C binding with pinned version |
| Errors | `thiserror` internally; stable public codes |
| Logging | stderr only |
| Build | Cargo with committed `Cargo.lock` |

Pin every dependency. Do not track moving model repository branches or unpinned ONNX Runtime binaries in release builds.

# 5. Model assets, revisions, and licensing

## 5.1 Required model pair

The component requires two distinct model repositories.

**TTS model:** `OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX`

Expected assets to verify at the pinned revision:

- `moss_tts_prefill.onnx`
- `moss_tts_decode_step.onnx`
- `moss_tts_local_decoder.onnx`
- `moss_tts_local_cached_step.onnx`
- `moss_tts_local_fixed_sampled_frame.onnx`
- `moss_tts_global_shared.data`
- `moss_tts_local_shared.data`
- `tokenizer.model`
- `tts_browser_onnx_meta.json`
- `browser_poc_manifest.json`

**Codec model:** `OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX`

Expected role/assets: reference-audio encoding and streaming/full audio-token decoding graphs, plus `codec_browser_onnx_meta.json` and all referenced external weights.

The codec is described upstream as approximately 20M parameters, 48 kHz stereo, a 12.5 Hz token stream, and RVQ with 16 codebooks. These are planning assumptions, not hard-coded constants: read and validate the pinned metadata at startup.

Do not use `OpenMOSS-Team/MOSS-TTS-Nano-100M` as the default runtime model. That repository is the PyTorch checkpoint, not the ONNX deployment pair. If a caller supplies it as the model ID, return `unsupported_format` and identify the ONNX repository expected. Never silently redirect.

## 5.2 Model resolution

Support:

- Default Hugging Face URI: `hf://OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX`, with the codec companion resolved from the component's pinned manifest.
- A local root containing both expected subfolders.
- A local TTS model directory plus explicit `codec_model` override.

The request and 4D API must make the codec model explicit in resolved configuration, even when it is automatically paired. Do not let a TTS-only cache entry be reported as a complete model installation.

## 5.3 Revision pinning and integrity

Before release:

- Pin exact revisions/commit hashes for both ONNX repositories.
- Pin the upstream source revision used as the oracle.
- Record every required filename, byte size, and SHA-256 hash.
- Validate model metadata, graph input/output names, tensor types, dimensions, and external-weight references.
- Reject incomplete or mismatched pairs.
- Store the revision and hashes in a versioned component manifest.
- Do not download from an unpinned `main` branch in a released build.

Downloads must use HTTPS resolve URLs for pinned revisions. Do not require `huggingface_hub` or Python. If authentication is required, read tokens from environment variables or a secure credential source; never accept tokens as command-line arguments or log them.

## 5.4 Licensing gate

The proposals report that the source repository uses Apache-2.0 while model-card wording about weight redistribution may be stale or unresolved. Do not infer that the ONNX weights can be redistributed merely because the source code is Apache-2.0.

Before shipping model weights, the release owner must review the exact pinned revisions and terms for both model repositories and document the result in `Documentation/Licensing.md`. Until then:

- Do not bundle model weights in the default component package.
- Do not describe the weights as cleared for commercial redistribution.
- Expose the model/revision/license metadata to integrators.
- Treat model licensing, ONNX Runtime licensing, dependency licensing, and component licensing as separate reviews.

# 6. Model execution and text frontend

## 6.1 ONNX graph pipeline

Treat the published graphs as distinct stages, not interchangeable variants. The Rust engine must inspect the actual graph signatures and upstream runtime implementation to determine:

- Which graph performs prefill.
- Which graph performs cached autoregressive decode.
- Which local decoder is used in each sampling mode.
- How shared external data files are resolved.
- Which graph owns sampling/randomness.
- How KV/cache tensors are passed and updated.
- Stop/EOS conditions and maximum frame semantics.
- How the codec's streaming decode state is advanced and flushed.

The manifest and metadata are the source of truth for graph configuration. Do not invent tensor names, shapes, or sampling semantics based on filenames.

## 6.2 Text preparation and normalization

This is a major implementation risk. Upstream uses WeTextProcessing/pynini in its Python path. Full parity is not assumed to be practical for a first Rust release.

Implement in layers:

1. Structural preparation: trim/collapse whitespace, normalize newlines, preserve meaningful punctuation, apply any required sentence-final punctuation behavior, detect CJK text, and split text at safe sentence/clause boundaries.
2. Tokenization: use the pinned `tokenizer.model` and a verified SentencePiece implementation.
3. Verbalization subset: implement and test a documented subset for numbers, dates, currency, and common abbreviations. Start with English, Chinese, and Japanese if those languages are confirmed by the pinned model.
4. Bypass: support `normalize_text: false` to pass caller-prepared text through the structural/tokenization path without verbalization.
5. Diagnostics: `doctor` must report the normalizer capability level per language.

Do not claim full WeTextProcessing parity until golden tests against the upstream Python pipeline pass. Document known divergences. Normalization must be deterministic and local/offline.

## 6.3 Language support

The proposals contain a list of 19 language codes while also referring to 20 languages. The listed codes are:

`zh, en, de, es, fr, ja, it, hu, ko, ru, fa, ar, pl, pt, cs, da, sv, el, tr`

This mismatch is an explicit verification item. Do not hard-code the number 20 or advertise a twentieth language until the pinned manifest/model card and upstream implementation confirm it. At runtime, use the verified allow-list from the pinned release manifest where possible. Unsupported codes return `language_not_supported`.

Use `auto` as a default only if the pinned upstream implementation actually supports it. Otherwise choose the model's documented default language and reject `auto`. Treat `language` as a normalization/chunking hint unless upstream evidence confirms that it is an explicit model conditioning input. Do not promise reliable mixed-language detection unless tested.

## 6.4 Long-text chunking

Long input must be split before synthesis using SentencePiece token counts and the upstream model's verified limits. The proposals suggest a 75-token budget; treat this as a starting hypothesis, not a guaranteed model limit.

Requirements:

- Prefer sentence boundaries, then clause/punctuation boundaries.
- Never split UTF-8 bytes or grapheme sequences arbitrarily.
- Keep each chunk within the verified token budget.
- Preserve punctuation and intended reading order.
- Add inter-chunk pauses only according to verified upstream behavior; expose/document the chosen pause policy.
- Stream each completed chunk to the same PCM distributor.
- Do not concatenate all generated waveforms in memory for streaming mode.
- Emit `chunk_started` and `chunk_completed` events.
- Cancellation must be checked between chunks and within autoregressive frame generation.

Tests must include CJK punctuation, no-whitespace languages, very long paragraphs, Unicode, and boundaries just below/at/above the token budget.

# 7. Voice selection and cloning

## 7.1 Voice sources

Support three voice sources:

1. **Built-in voice:** resolved from the pinned model manifest. Names and metadata must not be hard-coded in the 4D class.
2. **One-off reference audio:** a WAV file is encoded by the companion audio-tokenizer encoder at job start. The encoded prompt is used for that synthesis and is not persisted unless the user explicitly enrolls it.
3. **Enrolled voice profile:** a local profile created by an explicit enrollment operation and reused by ID/name.

The caller must choose one source per request. Supplying both `voice` and `prompt_audio` is an error unless a later documented API introduces a clear override flag.

Unknown built-in or enrolled voices return `voice_not_found`. Do not silently substitute the default voice.

## 7.2 Reference-audio validation

Version 1 accepts WAV only. Before encoding:

- Validate file existence, readability, size, duration, channel count, sample rate, and supported sample encoding.
- Apply a documented maximum file size and duration.
- Decode to float PCM.
- Resample to the codec's verified expected rate.
- Convert channel layout as required by the codec (the proposal assumes mono-to-stereo duplication; verify from metadata/runtime).
- Reject malformed or unsupported inputs with `prompt_audio_invalid` or `prompt_audio_unsupported`.
- Never log reference audio content or prompt codes.

Do not promise cloning quality from arbitrary recordings. Provide recording guidance: clean speech, low background noise, no clipping, and a suitable speaking sample. Exact duration guidance must be established by quality tests.

## 7.3 Voice profiles

Provide optional explicit enrollment:

`encode-voice` CLI command and `encodeVoice(promptAudio; profileFile; options)` 4D method.

A profile contains prompt codes and provenance metadata, for example:

- schema version;
- codec model ID and pinned revision;
- codec metadata/hash;
- creation timestamp;
- source audio hash (not source audio itself);
- source duration and source format;
- prompt-code payload.

Profiles are local voice identity data. Validate schema and codec revision on load. A profile created with an incompatible codec revision must fail with `voice_profile_invalid` or a specific compatibility error; never silently reinterpret it.

Provide `listVoices()`, `removeVoice(name)`, and explicit cache cleanup. Do not enroll implicitly during synthesis.

**Consent and privacy:** documentation must state that a user must have permission to clone the referenced person's voice. Voice profiles must be treated as sensitive voice identity data. Audio and profiles stay local and are never uploaded by the component.

# 8. Audio architecture

## 8.1 Canonical PCM

Expected canonical inference output: 48,000 Hz, two-channel, float32 interleaved PCM. Verify sample rate, channel count, and codec configuration from the pinned `codec_browser_onnx_meta.json` and runtime graph contract at model load time. Do not hard-code assumptions that may change with a future codec revision.

## 8.2 Output modes

| Mode | Behavior |
|---|---|
| `file` | Generate and write WAV; do not open an audio output device |
| `device` | Play through the selected output device; file is optional/not created |
| `both` | Play and write a WAV from the exact same PCM stream |

`both` is one synthesis, not two. The saved WAV samples must correspond to the canonical PCM sent to the playback branch (before any device-specific resampling/channel mapping).

## 8.3 PCM fan-out

```text
codec streaming decoder
          |
          v
    canonical PCM
          |
     PCM distributor
       /       \
      /         \
 WAV writer   bounded playback queue
                    |
              resample / map channels
                    |
             convert device format
                    |
                   CPAL
                    |
              selected device
```

Requirements:

- Use bounded queues; memory use must not grow with utterance duration.
- CPAL callback must not perform inference, disk I/O, blocking waits, or allocation-heavy work.
- WAV writing occurs on a separate worker, never inside the audio callback.
- Handle device underruns without crashing; report diagnostic counters/events.
- Define back-pressure behavior. Do not silently drop audio. Pause production where safe or fail with `audio_backpressure`.
- Ensure the writer finalizes a valid WAV header on success.
- Define partial-file behavior on cancellation.
- Do not delete caller-owned destination files during cleanup.

## 8.4 Device conversion and selection

Do not assume the selected device accepts 48 kHz stereo float32. Implement:

- Device enumeration with stable device identifier and human-readable name.
- Selection by device ID; `default` resolves to the current default output.
- Sample-rate conversion to a supported device rate.
- Channel mapping (stereo to mono or multichannel as supported).
- Conversion to the device's requested sample format.
- Clear behavior if a selected device disappears mid-job.
- `audio_device_not_found` / `audio_device_error` errors as appropriate.

## 8.5 WAV format

Required v1 output:

| Property | Value |
|---|---|
| Container | RIFF/WAVE |
| Encoding | Signed PCM 16-bit |
| Sample rate | 48,000 Hz |
| Channels | 2 (unless `mono: true`) |

`mono: true` downmixes to mono PCM16 at 48 kHz. Float32 WAV and MP3/Opus are not v1 requirements.

Write to a temporary sibling file and atomically rename on successful completion where practical. Respect `overwrite`; do not truncate a caller's existing file unless `overwrite: true`. Parent directory creation must follow an explicit option/policy. On cancellation, apply `partialFilePolicy` (`keep` as valid partial WAV or `delete`); document the default and test it.

## 8.6 Streaming and latency

The acceptance criterion is functional: playback begins before the complete utterance has been synthesized. Do not claim a fixed latency.

Emit and measure:

- `accepted`
- `started`
- `model_loaded`
- `voice_encoded` or `voice_loaded` when relevant
- `synthesis_started`
- `chunk_started`
- `first_audio`
- `playing`
- periodic `progress`
- `chunk_completed`
- terminal `completed`, `cancelled`, or `failed`

Record time-to-first-audio and total synthesis duration for diagnostics and performance tests.

# 9. Native CLI contract

## 9.1 Executable and command set

Executable: `moss-tts` (`moss-tts.exe`).

Commands:

| Command | Purpose |
|---|---|
| `version` | Executable, protocol, backend, ONNX Runtime versions |
| `synthesize` | One-shot synthesis |
| `serve` | Start persistent worker |
| `voices` | List built-in and enrolled voices |
| `devices` | Enumerate audio output devices |
| `models` | List logical model pairs and cache state |
| `download-model` | Download and validate both model halves |
| `status` | Report process/job status |
| `doctor` | Validate runtime, model assets, normalizer, voices, and audio subsystem |
| `encode-voice` | Encode reference WAV into a reusable local profile |

Keep Phonon's command names and intent. MOSS-only functionality is additive.

## 9.2 CLI syntax

Use a JSON request file or stdin JSON for synthesis. Do not place long text, voice prompt contents, or arbitrary user data directly into shell command strings.

```bash
moss-tts version
moss-tts doctor --json
moss-tts voices --json
moss-tts devices --json
moss-tts models --json
moss-tts download-model --model hf://OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX
moss-tts synthesize --request request.json
moss-tts serve
moss-tts encode-voice --request encode-voice.json
moss-tts status --job-id <job-id>
```

Common options where applicable:

- `--request <file>`
- `--model <id-or-path>`
- `--codec-model <id-or-path>`
- `--cache-folder <path>`
- `--offline`
- `--json`

Convenience flags may be provided, but must translate to the exact same validated internal request structure. Do not create a second semantics path for flag-based synthesis.

## 9.3 Synthesis request schema

The following is the proposed stable protocol-v1 shape. Fields not confirmed by upstream must remain documented as conditional/experimental until verified.

```json
{
  "protocol": 1,
  "request_id": "request-uuid",
  "operation": "synthesize",
  "text": "Hello from 4D.",
  "model": "hf://OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX",
  "codec_model": "hf://OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX",
  "language": "en",
  "voice": "default",
  "prompt_audio": null,
  "prompt_text": null,
  "execution_provider": "cpu",
  "threads": 0,
  "quantization": "auto",
  "sample_mode": null,
  "seed": null,
  "max_new_frames": null,
  "chunk_token_budget": 75,
  "normalize_text": true,
  "rate": 1.0,
  "output": {
    "mode": "both",
    "file": "/absolute/path/speech.wav",
    "device": "default",
    "mono": false,
    "overwrite": false,
    "partial_file_policy": "delete"
  }
}
```

### Field semantics

| Field | Meaning / validation |
|---|---|
| `protocol` | Required integer; currently `1` |
| `request_id` | Caller-generated unique request identifier |
| `operation` | `synthesize` |
| `text` | Required non-empty UTF-8 text |
| `model` | ONNX TTS model ID/path only |
| `codec_model` | Companion codec model ID/path |
| `language` | Verified model language code; `auto` only if verified |
| `voice` | `default`, `builtin:<name>`, or `profile:<id-or-path>` |
| `prompt_audio` | Optional local WAV path; mutually exclusive with non-default `voice` |
| `prompt_text` | Reserved until upstream conditioning behavior is verified; reject non-empty values if not implemented |
| `execution_provider` | `cpu` in v1; reject `cuda` unless a separately packaged/tested CUDA build exists |
| `threads` | `0` means automatic; otherwise positive bounded integer |
| `quantization` | `auto` only in v1 |
| `sample_mode` | Only verified values; proposed `fixed`, `full`, `greedy`, pending upstream verification |
| `seed` | Accept only if deterministic seed semantics are proven |
| `max_new_frames` | Optional generation cap; verify frame semantics from manifest/runtime |
| `chunk_token_budget` | Internal chunk budget, default provisional 75; enforce verified limit |
| `normalize_text` | Enable documented normalizer subset |
| `rate` | `1.0` only in v1; any other value returns `unsupported_option` |
| `output.mode` | `file`, `device`, or `both` |
| `output.file` | Required for `file` and `both` |
| `output.device` | Device ID or `default`; required for `device` and `both` |
| `output.mono` | Optional downmix for WAV output |
| `output.overwrite` | Explicit permission to replace an existing file |
| `output.partial_file_policy` | `keep` or `delete` on cancellation |

Do not accept unknown fields silently. Decide whether protocol-v1 unknown fields are rejected or ignored for forward compatibility, document that rule, and keep it consistent. Unsupported recognized fields must produce structured errors.

## 9.4 Persistent worker control

One JSON object per input line:

```json
{"protocol":1,"operation":"synthesize","request_id":"...","text":"Hello."}
{"protocol":1,"operation":"cancel","job_id":"..."}
{"protocol":1,"operation":"status","job_id":"..."}
{"protocol":1,"operation":"shutdown"}
```

A worker may receive multiple requests over its lifetime. It must serialize jobs according to the concurrency policy and must not reload models for every request unless the model/provider configuration changes.

## 9.5 JSON Lines event protocol

stdout is reserved for exactly one JSON object per line. stderr is for diagnostics and logs. Example:

```json
{"protocol":1,"event":"accepted","job_id":"job-123"}
{"protocol":1,"event":"started","job_id":"job-123"}
{"protocol":1,"event":"model_loaded","job_id":"job-123","model":"OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX","codec_model":"OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX"}
{"protocol":1,"event":"voice_encoded","job_id":"job-123","prompt_frames":63,"prompt_duration_ms":5040}
{"protocol":1,"event":"synthesis_started","job_id":"job-123","chunk_count":2}
{"protocol":1,"event":"chunk_started","job_id":"job-123","chunk_index":0,"chunk_count":2}
{"protocol":1,"event":"first_audio","job_id":"job-123","elapsed_ms":210}
{"protocol":1,"event":"playing","job_id":"job-123","device_id":"default"}
{"protocol":1,"event":"progress","job_id":"job-123","audio_duration_ms":1200}
{"protocol":1,"event":"chunk_completed","job_id":"job-123","chunk_index":0,"chunk_count":2}
{"protocol":1,"event":"completed","job_id":"job-123","duration_ms":3400,"output_file":"/absolute/path/speech.wav","sample_rate":48000,"channels":2,"encoding":"pcm_s16le"}
```

Protocol rules:

- Every event includes `protocol` and `event`; job-scoped events include `job_id`.
- Event names and field types are stable and documented.
- All output is serialized through a JSON library.
- Never print human-readable progress to stdout.
- Keep stderr separate in the 4D process adapter.
- Older clients must safely ignore unknown additive events.
- Perform protocol compatibility validation at worker startup.
- Emit exactly one terminal event per accepted job.
- Do not report `completed` until WAV finalization and playback completion policy are satisfied.

## 9.6 Cancellation

Cancellation is a control message associated with a job ID. The inference loop checks cancellation during autoregressive frame generation, not only between chunks. The codec decoder, PCM distributor, writer, and playback queue must also observe cancellation.

On cancellation:

1. Stop generating new frames.
2. Stop or flush playback according to a documented policy.
3. Finalize or delete partial output according to `partial_file_policy`.
4. Release per-job resources.
5. Emit one terminal `cancelled` event.

Killing the worker is an emergency fallback, not normal job cancellation.

# 10. Public 4D API

## 10.1 Public class and constructor

Use one public class: `cs.Moss.TTS`.

```4d
var $tts : cs.Moss.TTS

$tts:=cs.Moss.TTS.new({\
    backend: "server"; \
    model: "hf://OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX"; \
    codecModel: "hf://OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX"; \
    language: "en"; \
    voice: "default"; \
    rate: 1.0; \
    threads: 0; \
    cacheFolder: Folder(fk user preferences folder).folder("MossTTS"); \
    offline: False; \
    executionProvider: "cpu"; \
    normalizeText: True; \
    timeout: 300})
```

Defaults:

- `backend`: `server`
- `model`: default TTS ONNX model
- `codecModel`: default codec ONNX model
- `language`: verified model default; use `auto` only if confirmed
- `voice`: `default`
- `rate`: `1.0`
- `threads`: `0` (automatic)
- `cacheFolder`: component-specific user cache
- `offline`: `False`
- `executionProvider`: `cpu`
- `normalizeText`: `True`
- Output mode: explicit per synthesis call; no ambiguous implicit mode.

## 10.2 Configuration methods

Provide Phonon-compatible methods where meaningful:

- `setModel(model)`
- `setCodecModel(model)`
- `setLanguage(language)`
- `setVoice(voice)`
- `setRate(rate)`
- `setThreads(count)`
- `setDevice(deviceID)`
- `setCacheFolder(folder)`
- `setOffline(boolean)`
- `setBackend("cli" | "server")`
- `setExecutionProvider(value)`
- `setNormalization(enabled-or-mode)`
- `setSampleMode(value)` only if verified
- `setSeed(value)` only if verified

Validation rules:

- `setRate(value)` accepts only `1.0` in v1; otherwise return `unsupported_option`.
- `setQuantization` is not part of the public v1 API unless a verified quantized graph variant is implemented. If retained solely for Phonon call-site compatibility, only `auto` may be accepted and all other values must fail.
- Do not add no-op setters.
- Validate eagerly and return the standard result envelope.
- Changing model pair or execution provider requires worker restart. Do not imply hot-swapping.

## 10.3 Synthesis methods

Preserve Phonon's method shape and semantics:

- `synthesize(text; file; options)` — file-only synthesis.
- `speak(text; options)` — asynchronous device playback.
- `speakToFile(text; file; options)` — asynchronous file synthesis.
- `speakAndRecord(text; file; options)` — simultaneous playback and recording from the same PCM stream.
- `play(file; options)` — optional utility to play an existing supported audio file; not the primary synthesis path.

Per-call options may include `language`, `voice`, `promptAudio`, `device`, `overwrite`, `mono`, `normalizeText`, `partialFilePolicy`, and verified sampling controls.

Example:

```4d
var $job : Object
$job:=$tts.speakAndRecord(\
    "This audio is played and recorded simultaneously."; \
    Folder(fk desktop folder).file("speech.wav"); \
    {promptAudio: Folder(fk desktop folder).file("reference.wav"); \
     device: "default"; \
     overwrite: True})
```

## 10.4 Job API

Returned job handles expose:

- `id`
- `status()`
- `wait(timeout?)`
- `cancel()` / `stop()`
- `isFinished()`
- `result()`

Optional component methods:

- `getStatus(jobID)`
- `stop(jobID)`
- `stopAll()`

Do not expose raw `SystemWorker` objects as the public API.

Job status should include:

- `job_id`, `state`, `stage`
- `created_at`, `started_at`
- `first_audio_ms`, `audio_duration_ms`, `elapsed_ms`
- `chunk_index`, `chunk_count`
- `voice_kind`
- `output_file`, `device_id`
- `error`

State machine:

`queued -> initializing -> loading_model -> running -> playing -> completed`

Terminal alternatives: `cancelled`, `failed`. Stages may be skipped when applicable. Transitions are monotonic; terminal states never transition back.

## 10.5 Discovery and maintenance API

Provide:

- `listVoices(options?)`
- `listLanguages()`
- `listDevices()`
- `listModels()`
- `downloadModel(model; options?)`
- `isModelCached(model)`
- `clearModelCache(model?)` — explicit destructive operation
- `encodeVoice(promptAudio; profileFile; options?)`
- `removeVoice(name)` — explicit destructive operation
- `version()`
- `doctor()`
- `terminate()`

`listVoices()` returns structured rows such as `name`, `kind` (`builtin` or `profile`), `language_hint` when known, `is_default`, and profile provenance where relevant. Built-in voice names come from the pinned manifest, not hard-coded source code.

`listModels()` reports TTS and codec cache status separately, revisions, validation status, and total size. `isModelCached()` is true only when both halves validate.

`doctor()` reports executable/runtime versions, ONNX Runtime version, available execution providers, both model halves, graph/metadata validation, normalizer capability by language, voice profile compatibility, and audio-device status.

`terminate()` cancels jobs and shuts down the persistent worker cleanly. It must be idempotent.

## 10.6 Result envelope

All public methods use the Phonon result envelope.

Success:

```json
{"ok":true,"value":{"job_id":"..."},"error":null}
```

Failure:

```json
{
  "ok":false,
  "value":null,
  "error":{
    "code":"model_not_cached",
    "message":"The complete TTS and codec model pair is not available in offline mode.",
    "details":{"missing":"codec"}
  }
}
```

Completed synthesis result should include file (when applicable), sample rate, channels, encoding, duration in milliseconds, model, codec model, revisions, voice, voice kind, chunk count, and job ID. Hosts must not assume Phonon's 24 kHz mono output; MOSS output is expected to be 48 kHz stereo, subject to the pinned codec contract.

# 11. Component structure

Follow `4d-component-template` and Phonon conventions. Do not invent a parallel layout if the template already defines one.

```text
moss-tts-4d/
  .github/
    workflows/
      ci.yml
      build.yml
      publish.yml
  Project/
    Sources/
      Classes/
        TTS.4dm
        _CLI.4dm
        _Process.4dm
        _WorkerController.4dm
        _Job.4dm
        _Settings.4dm
      Methods/
        _CaptureError.4dm
        TEST_TTS.4dm
    Resources/
      bin/
        macOS/
          moss-tts
          libonnxruntime.dylib
        Windows/
          moss-tts.exe
          onnxruntime.dll
      models/              # optional bundled/offline edition only
      voices/              # optional curated profiles, only with consent/rights
      licenses/
      logo.png
      logo.svg
  rust/
    Cargo.toml
    Cargo.lock
    src/
      main.rs
      protocol/
      engine/
        tts.rs
        codec.rs
        sampling.rs
        manifest.rs
      frontend/
        normalize.rs
        tokenizer.rs
        chunk.rs
      voice/
        builtin.rs
        reference.rs
        profile.rs
      audio/
        distributor.rs
        device.rs
        resample.rs
        wav.rs
      model/
        cache.rs
        download.rs
        manifest.rs
      jobs/
        scheduler.rs
        cancellation.rs
  Documentation/
    Classes/TTS.md
    Architecture.md
    CLI.md
    Models.md
    VoiceCloning.md
    Troubleshooting.md
    Licensing.md
  tests/
    cli/
    protocol/
    inference/
    audio/
    host/
    oracle/
  template.json
  README.md
  LICENSE
```

Keep generic process management and executable resolution separate from MOSS-specific inference and voice code. Reuse or adapt Phonon's `_CLI`, `_Process`, `_WorkerController`, `_Job`, and `_Settings` patterns where appropriate.

# 12. Process management and lifecycle

## 12.1 Executable resolution

Resolve the bundled executable only from `Resources/bin/<platform>/`. Do not silently fall back to an arbitrary executable on `PATH`.

Targets:

- macOS universal (arm64 + x86_64)
- Windows x64

Return `unsupported_platform`, `unsupported_architecture`, or `missing_executable` as appropriate.

## 12.2 Process launch

- Pass arguments as an argument collection, never a shell-concatenated string.
- Reject NUL characters.
- Prefer request files or stdin JSON over command-line text.
- Use a controlled working directory and environment.
- Keep stdout and stderr separate.
- Handle partial stdout chunks safely; retain incomplete trailing JSONL lines.
- Handle multiple events arriving in one chunk.
- Handle UTF-8 and CRLF.
- Enforce startup and operation timeouts.
- Detect unexpected process exit.
- Do not leave orphan processes after 4D exits.

## 12.3 Concurrency and worker binding

Default: multiple queued jobs, one active synthesis per worker, no overlapping playback. Do not permit unbounded simultaneous model loads. A worker is bound to a model pair and execution provider. Changing either requires a controlled restart. Enrollment uses the same serialized worker lane because it consumes the codec session.

# 13. Error handling

Use Phonon's stable codes wherever the meaning matches, then add MOSS-specific codes.

| Code | Meaning |
|---|---|
| `invalid_argument` | Invalid parameter or conflicting options |
| `empty_text` | Empty or whitespace-only input |
| `unsupported_platform` | OS not supported |
| `unsupported_architecture` | CPU architecture not supported |
| `missing_executable` | Bundled executable missing |
| `launch_failed` | Native process could not start |
| `protocol_mismatch` | Incompatible protocol version |
| `model_not_found` | Model ID/path does not exist |
| `model_not_cached` | Required model pair is not cached in offline mode |
| `model_download_failed` | Download failed |
| `model_load_failed` | Model graph/session failed to load |
| `unsupported_format` | Supplied model format is not supported (e.g. PyTorch checkpoint) |
| `voice_not_found` | Unknown built-in or profile voice |
| `voice_profile_invalid` | Profile malformed or incompatible with codec revision |
| `prompt_audio_not_found` | Reference WAV missing |
| `prompt_audio_unsupported` | Reference audio format/layout unsupported |
| `prompt_audio_invalid` | Reference WAV corrupt, too large, too long, or otherwise invalid |
| `language_not_supported` | Language code is not in the verified allow-list |
| `normalization_failed` | Text preparation/normalization failed |
| `unsupported_option` | Recognized option cannot be honored by this build/backend |
| `output_file_error` | WAV creation/write/finalization failed |
| `audio_device_not_found` | Requested output device unavailable |
| `audio_device_error` | Device initialization or playback failed |
| `audio_backpressure` | Bounded PCM queue cannot keep up safely |
| `cancelled` | Job cancelled |
| `timeout` | Operation timed out |
| `process_terminated` | Worker exited unexpectedly |
| `backend_error` | Inference backend failure |
| `internal_error` | Unexpected internal failure |

Error messages may include safe upstream diagnostics. Never leak access tokens, prompt codes, reference-audio contents, or unnecessary sensitive paths.

# 14. Security and privacy

- All inference is local after explicit model acquisition.
- Network access is limited to explicit model downloads.
- Never transmit user text, reference audio, prompt codes, or voice profiles.
- Do not log full input text by default.
- Do not log reference audio paths at normal log levels.
- Never log access tokens.
- Use per-user cache and temporary directories with restrictive permissions.
- Validate model, output, reference-audio, and profile paths.
- Do not accept shell fragments or arbitrary executable paths from request options.
- Use loopback-only authenticated IPC if a binary side channel is required.
- Clean up temporary files, pipes, sockets, and stale job directories.
- Voice cloning requires permission from the person whose voice is used; document applicable consent and legal responsibilities.
- Treat profile files and prompt-code payloads as voice identity data.

# 15. Testing and acceptance criteria

## 15.1 Upstream oracle / parity tests

The upstream Python ONNX runtime is a test oracle only. Pin its revision and use the same pinned ONNX pair.

For fixed text, language, built-in voice, sampling configuration, and seed (only if seed determinism is verified):

- Compare generated token/frame sequences where deterministic.
- Compare waveform statistics and audio similarity within documented tolerances where floating-point execution differs.
- Compare reference-audio encoding prompt codes.
- Compare streaming decode against full decode.
- Verify sampling behavior and EOS/stop conditions.

If deterministic behavior is not available upstream, document that fact and use repeatability/statistical tests rather than claiming bit-exact parity.

## 15.2 Rust tests

- Request schema validation and conflicting voice/prompt rejection.
- JSONL parser/serializer, including partial lines and Unicode.
- Model-pair resolution, revision pinning, hashes, and cache atomicity.
- Missing/corrupt TTS or codec half.
- Graph metadata/signature validation.
- Voice resolution and profile compatibility.
- Text normalization golden cases.
- SentencePiece tokenization and chunker boundaries.
- CJK and right-to-left text.
- WAV header, duration, channel count, sample rate, encoding.
- PCM fan-out sample identity.
- Resampling and channel conversion.
- Bounded queue saturation and back-pressure.
- Cancellation during voice encoding, prefill, decode, chunk transition, and playback.
- Device enumeration failure/disconnection.
- Worker startup, multiple sequential jobs, and clean shutdown.
- Offline operation with both halves cached and early failure when either half is absent.

## 15.3 CLI tests

- `version`, `doctor`, `voices`, `devices`, and `models` produce valid structured output.
- `synthesize` creates a valid WAV.
- Invalid options exit non-zero and emit structured errors.
- PyTorch model ID returns `unsupported_format`.
- Unknown voice/language returns the documented error.
- `rate != 1.0` returns `unsupported_option`.
- CPU-only build rejects CUDA rather than silently falling back.
- `both` output contains the same canonical samples as the playback branch.
- Cancellation emits exactly one terminal `cancelled`.
- Worker accepts multiple requests without reloading sessions unnecessarily.

## 15.4 4D host tests

- Component loads and `cs.Moss.TTS` is discoverable.
- Constructor defaults and setters validate correctly.
- File synthesis returns a valid result envelope.
- `speak` returns a job handle promptly.
- Job status and event parsing work with fragmented stdout.
- `speakAndRecord` plays and records one stream.
- Cancellation, `stopAll`, and idempotent `terminate` work.
- Unicode, quotes, newlines, CJK, Arabic/Persian RTL text, paths with spaces, and non-ASCII paths work.
- Voice enrollment/list/use/remove works.
- No child process remains after shutdown.

## 15.5 Platform matrix

Required on macOS Apple Silicon, macOS Intel, and Windows x64:

- Component load and executable launch.
- ONNX Runtime load.
- Model-pair download, integrity validation, and offline load.
- WAV synthesis.
- Built-in voice synthesis.
- Reference-audio cloning and profile round-trip.
- Device enumeration and playback.
- Simultaneous playback and recording.
- Playback begins before the complete utterance is synthesized.
- Cancellation and device-disconnect handling.
- Unicode smoke tests for every verified language.
- Long-text memory remains bounded.
- Clean shutdown.

Performance must be measured on named reference hardware. Do not turn an upstream speed claim into a product guarantee. Record real-time factor and time-to-first-audio in release qualification.

## 15.6 Definition of done

Version 1.0 is complete only when:

1. The 4D component loads on all target platforms.
2. The native runtime has no Python/PyTorch dependency.
3. Both model halves are pinned, hash-validated, and license-reviewed.
4. WAV, device, and `both` modes work.
5. Playback starts before synthesis finishes.
6. `both` uses one inference/PCM stream and produces matching file samples.
7. Voice cloning and profile lifecycle work.
8. Long-text chunking is bounded and intelligible.
9. Cancellation and cleanup work at all relevant stages.
10. Cache, download, and offline behavior are correct.
11. Phonon-compatible requests/events/API work wherever promised.
12. Unsupported semantics fail explicitly.
13. Oracle, CLI, host, and platform tests pass.
14. Documentation and licensing notices are complete.

# 16. Implementation plan and gating spikes

Do not start by implementing the full 4D wrapper. Prove the model runtime first.

**Phase 0 — upstream inspection and release pinning (gate)**

- Inspect the TTS and codec ONNX repositories at exact revisions.
- Read model cards, licenses, manifest, metadata JSON, graph I/O, external data references, and upstream Python runtime.
- Verify the actual language list, built-in voices, defaults, sampling modes, seed behavior, frame budget, reference-audio requirements, and codec streaming algorithm.
- Pin hashes and create `Documentation/Models.md` and `Documentation/Licensing.md`.

**Phase 1 — native inference spike (gate)**

- Load all required ONNX sessions in Rust.
- Reproduce one short built-in-voice utterance in file mode.
- Compare with the upstream ONNX Python oracle.
- Confirm CPU performance and memory use.
- If graph parity cannot be achieved, stop and resolve before building the host API.

**Phase 2 — codec and streaming spike (gate)**

- Implement reference-audio encode.
- Implement incremental codec decode with correct context/cache/flush behavior.
- Measure time-to-first-audio.
- Prove one PCM stream can feed a WAV writer and CPAL without sample loss or unbounded buffering.

**Phase 3 — frontend**

- SentencePiece integration.
- Structural preparation.
- Normalization subset and golden tests.
- Long-text chunking and inter-chunk pause behavior.

**Phase 4 — voices and profiles**

- Built-in voice resolution from manifest.
- Reference WAV validation and encoding.
- Profile schema, compatibility, listing, and deletion.

**Phase 5 — native CLI and worker**

- Request validation.
- Versioned JSONL protocol.
- Persistent worker and one-shot mode.
- Job scheduler, progress, cancellation, and shutdown.

**Phase 6 — 4D component**

- Adapt shared Phonon process helpers.
- Implement `cs.Moss.TTS`, settings, job handles, result envelopes, and discovery methods.
- Validate against actual target 4D version and template conventions.

**Phase 7 — packaging and release**

- macOS universal and Windows x64 CI.
- Bundle pinned ONNX Runtime libraries.
- Sign/notarize macOS nested binaries as required.
- Verify Windows runtime dependencies.
- Publish checksums, notices, documentation, and release artifacts.

# 17. Known risks and explicit verification register

The following items are not settled by the proposals and must be closed before release.

| ID | Verification item | Required evidence / action |
|---|---|---|
| V-01 | Exact TTS and codec revisions | Pin immutable revisions and SHA-256 hashes |
| V-02 | Model weight redistribution terms | Review exact model repository terms; document separately from source license |
| V-03 | ONNX graph I/O contracts | Inspect every graph's names, shapes, types, and external weights |
| V-04 | Autoregressive algorithm | Reproduce upstream prefill, KV cache, decode, sampling, stop conditions |
| V-05 | Sampling modes and seed | Verify `fixed`, `full`, `greedy` and where randomness occurs |
| V-06 | Codec streaming algorithm | Verify frame budget, temporal context, overlap/cache, flush behavior |
| V-07 | Audio format | Read metadata and verify sample rate/channels/dtype at runtime |
| V-08 | Language count | Proposals list 19 codes while claiming 20; verify actual supported set |
| V-09 | `auto` language behavior | Verify whether upstream supports detection or requires explicit code |
| V-10 | Built-in voices | Read manifest schema and enumerate actual voices |
| V-11 | Reference audio constraints | Verify accepted sample rates, channels, duration, and prompt requirements |
| V-12 | `prompt_text` | Do not expose as functional conditioning until upstream path proves it is used |
| V-13 | Normalization parity | Measure Rust subset against WeTextProcessing; document gaps |
| V-14 | Chunk budget | Verify 75-token proposal against actual model limits |
| V-15 | Speaking rate | No v1 control; reject values other than 1.0 |
| V-16 | Execution providers | CPU baseline; test CUDA separately before exposing it |
| V-17 | ONNX Runtime platform floor | Confirm minimum OS/architecture for pinned binaries |
| V-18 | 4D binary audio transport | Verify `SystemWorker` capabilities; choose pipe or authenticated loopback IPC |

Do not mark any item verified merely because it appears in a proposal. Record evidence, source revision, and test results.

# 18. Documentation and release deliverables

The repository must include:

- `README.md` — installation, quick start, supported platforms, limitations.
- `Documentation/Classes/TTS.md` — complete 4D public API.
- `Documentation/Architecture.md` — process, inference, codec, and audio pipeline.
- `Documentation/CLI.md` — commands, request schema, event protocol.
- `Documentation/Models.md` — model pair, revisions, hashes, cache layout.
- `Documentation/VoiceCloning.md` — reference recording guidance, consent, profiles.
- `Documentation/Troubleshooting.md` — common model, device, cache, and runtime errors.
- `Documentation/Licensing.md` — component, model, runtime, and dependency notices.
- `Cargo.lock`, CI workflows, test fixtures, oracle scripts, and release checksums.

Default distribution must not include model weights. An explicitly labeled offline/bundled edition may include them only after licensing approval and with both halves included and hash-validated.

# 19. Reference materials

**Primary compatibility reference**

- Phonon design: https://github.com/miyako/Phonon/blob/main/DESIGN.md
- 4D component template: https://github.com/miyako/4d-component-template

**MOSS upstream**

- Source repository: https://github.com/OpenMOSS/MOSS-TTS-Nano
- PyTorch checkpoint (not the component's runtime model): https://huggingface.co/OpenMOSS-Team/MOSS-TTS-Nano-100M
- TTS ONNX export: https://huggingface.co/OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX
- Audio tokenizer ONNX export: https://huggingface.co/OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX

The reference implementations and model repositories are subject to change. Pin and inspect exact revisions before implementation and release.

---

## Final instruction to the developer

Build the smallest reliable implementation that satisfies the v1 acceptance criteria. Treat Phonon as the compatibility contract for the host-facing API and process protocol, not as evidence that MOSS has identical model semantics. Preserve syntax where possible; fail loudly where behavior differs. Prioritize ONNX parity, correct codec streaming, synchronized PCM fan-out, bounded memory, cancellation, and a no-Python runtime. Do not add speculative model controls merely because they appear in a proposal.
