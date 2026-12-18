# Voice Cloning

Enrolled voice profiles, the `encode-voice` command that creates them, the reference-audio limits this build enforces, and the consent and privacy expectations that come with a cloned voice.

## Two kinds of voice

| Kind | Source | Name used in `voice` |
| --- | --- | --- |
| Built-in voice | `builtin_voices` in the pinned TTS manifest, `browser_poc_manifest.json` | Its `voice` string, optionally prefixed `builtin:` |
| Enrolled profile | A JSON file that `moss-tts encode-voice` derives from your own WAV | The profile name, which is also the file stem |

Built-in voices are read-only model assets; this build does not add, rename or
delete them, and `README.md` counts eighteen upstream. Enumerate what your cache
has rather than assuming a list:

```sh
moss-tts voices
```

The response is `{protocol, version, builtin:[{voice, language}], enrolled:[{voice, codec_revision, created_at}], profiles_dir}`,
with `invalid:true` when a profile file cannot be parsed. `voices` needs only the
TTS manifest, not the ONNX weights.

Resolution in `synthesize` (`resolve_builtin_voice`, then `load_enrolled_voice`):

- An omitted, empty or `"default"` voice selects the first built-in voice.
- Any other value is matched against built-in names first, after stripping a
  `builtin:` prefix; a profile whose name collides with a built-in is unreachable.
- Only when no built-in matches is the string treated as a profile name, and if
  neither matches the call fails with `voice_not_found` and lists the built-ins.

The 4D class has no enrollment method: `cs.Moss.TTS` exposes `version`, `models`,
`voices`, `doctor` and `synthesize` (see `component/MOSS-TTS/Documentation/Classes/TTS.md`).

## Accepted reference audio

These constraints are what `cli/src/audio.rs` and the `encode-voice` handler
actually do. There is no duration window, quality gate or silence handling.

| Property | Behaviour in this build |
| --- | --- |
| Container, path | RIFF/WAVE decoded by hound; other containers or encodings fail with `prompt_audio_unsupported`, an unreadable path with `prompt_audio_not_found` |
| Sample rate | Any rate; linearly resampled to the codec rate read from `codec_browser_onnx_meta.json` |
| Channels | Any count; mono is duplicated to the codec channel count, extra channels are dropped |
| Sample format | Float samples used as-is; integer samples of any depth scaled by 2^(bits-1) |
| Empty input | Zero decoded frames fails with `prompt_audio_invalid` |
| Duration | No minimum beyond a single frame and no maximum: the whole file is read into memory, once for the hash and once for decoding |
| Silence, noise, level | No trimming, no voice-activity detection, no loudness normalisation, no clipping detection |

Everything in the file, including silence and background noise, is encoded into the
prompt codes, so trim and clean the recording first. DESIGN.md section 17 keeps
upstream reference-audio constraints as V-11: this is build behaviour, not a
verified upstream specification.

## The `encode-voice` request

`encode-voice` reads a protocol-v1 JSON request file and rejects unknown fields.

```json
{"protocol": 1, "operation": "encode-voice", "name": "me",
 "prompt_audio": "/Users/me/Recordings/me-reference.wav",
 "prompt_text": "This is the sentence I recorded for my voice profile.",
 "overwrite": false}
```

| Field | Type | Meaning |
| --- | --- | --- |
| `protocol`, `operation` | integer, text | Must be `1` and `encode-voice`, or `protocol_mismatch` / `invalid_arguments` |
| `name` | text | Profile name: 1-63 ASCII letters, digits, `-` or `_`, not starting with `-` |
| `prompt_audio` | text | Path of the reference WAV; required |
| `prompt_text` | text | Optional transcript, stored verbatim in the profile |
| `output_file`, `overwrite` | text, boolean | Optional destination, defaulting to `<cache>/profiles/<name>.json`; an existing file fails with `output_file_error` unless `overwrite` is `true` |
| `request_id` | text | Optional correlation id, echoed in the response |

```sh
moss-tts encode-voice --request encode.json
moss-tts encode-voice --request - < encode.json   # request on stdin
```

The command loads the full engine, so both model pairs must be cached (see
`Documentation/Models.md`). Success prints `{protocol:1, request_id,
status:"completed", voice, file, frames}`, where `frames` is the codec frame count.

## Profile file layout

Profiles are plain JSON in a `profiles` directory inside the model cache folder,
named after the profile:

```sh
~/Library/Caches/moss-tts/models/profiles/me.json
%LOCALAPPDATA%\moss-tts\models\profiles\me.json
```

`README.md` refers to a cache `voices/` directory. The code creates and searches
`profiles/` instead (`profiles_dir` in `cli/src/main.rs`), and `voices` reports the
absolute path it used as `profiles_dir`.

| Field | Value |
| --- | --- |
| `kind`, `schema_version` | Always `"moss-tts-voice-profile"` and `1` |
| `name` | The profile name, which must also match the file stem to be found |
| `codec_model` | `hf://` plus the pinned codec repository |
| `codec_revision` | The pinned codec revision this binary was built with |
| `created_at`, `source_audio_sha256` | Unix time in seconds at enrollment, and the SHA-256 of the reference WAV bytes; the audio itself is not stored |
| `source_duration_seconds`, `source_format` | Decoded duration after resampling, and `wav/<rate>Hz/<channels>ch` of that decoded buffer, not of the original file |
| `prompt_text` | The transcript, or `null` when it was omitted |
| `prompt_audio_codes` | One array of codec tokens per frame, each of `num_quantizers` integers |

```json
{"kind":"moss-tts-voice-profile","schema_version":1,"name":"me",
  "codec_model":"hf://OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX",
  "codec_revision":"ceff0d0749bfb3fa2d61149794ec6feef0d1e1ae",
  "created_at":1766000000,"source_audio_sha256":"<64 hex characters>",
  "source_duration_seconds":9.87,"source_format":"wav/48000Hz/2ch",
  "prompt_audio_codes":[[17,4021,88,7]]}
```

The code array is abbreviated; a real profile has one row per encoded frame. On
load, `read_enrolled_profile` and `load_enrolled_voice` require `kind`,
`schema_version:1`, a `codec_revision` equal to this binary's pin, and a non-empty
`prompt_audio_codes` array. Anything else fails with `voice_profile_invalid`.

## The transcript and `prompt_text`

The documented rule is that a reference recording is enrolled with its exact
transcript. This build does not use that transcript as conditioning:

- `encode-voice` stores `prompt_text` verbatim and never reads it back; the codes
  come from the audio alone.
- `synthesize` accepts `prompt_text` only when it is empty or whitespace. Any
  non-empty value fails with `unsupported_option`, "prompt_text is reserved until
  upstream conditioning is verified". The 4D `promptText` option reaches that same
  field and fails the same way.
- Nothing in `cli/src/engine.rs` consumes a transcript when building prompt rows.

An inaccurate transcript cannot change the audio in this build; it only misleads
whoever reads the profile later. Record the true transcript anyway: the profile is
provenance data, and DESIGN.md register item V-12 keeps conditioning unverified.

## Using a profile

From 4D, pass the profile name as `voice`; do not also pass `promptAudio`.

```4d
var $tool : cs.Moss.TTS
var $options; $result : Object
$tool:=cs.Moss.TTS.new("macOS-universal")  // "Windows-x64" on Windows
$options:=New object("text"; "This is spoken in my enrolled voice.";\
  "outputFile"; "/Users/me/Desktop/cloned.wav"; "voice"; "me"; "overwrite"; True)
$result:=$tool.synthesize($options)
If (Not($result.ok))
  ALERT($result.error.code+": "+$result.error.message)
End if
```

From the CLI, the same voice in a synthesis request (a profile can be reused for
any text, cannot be combined with `prompt_audio` unless `voice` stays `"default"`,
and is not consulted when a built-in voice of the same name exists):

```json
{"protocol":1,"operation":"synthesize","text":"This is spoken in my enrolled voice.",
 "voice":"me","language":"en","rate":1.0,
 "output":{"mode":"file","file":"/Users/me/Desktop/cloned.wav","overwrite":true}}
```

```sh
moss-tts synthesize --request synth.json
```

## Determinism

- `seed` defaults to `1234`, `sample_mode` to `fixed`. One `Pcg64` generator, seeded
  from `seed`, is created per synthesis call and shared by every text chunk, so the
  same seed, text and chunking reproduce the same frames in `fixed` and `full`
  modes. `greedy` uses no randomness.
- Encoding performs no sampling, so the same samples give the same codes; the
  profile file still differs because `created_at` is a timestamp.
- Bit-identical output across machines, CPU vendors or ONNX Runtime builds is not
  established here; only same-binary reproducibility is implied.

Keep `seed` fixed when comparing two profiles, or a difference says nothing.

## Portability

A profile contains no absolute paths and no audio, so a cache folder can be copied
to another machine or shared read-only. Two rules follow:

- The receiving binary must pin the same codec revision. A profile from another
  codec pin fails with `voice_profile_invalid`; re-enroll rather than editing
  `codec_revision`.
- Only `<cache>/profiles/<name>.json` is found by name, so a profile written
  through `output_file` elsewhere must be copied into the `profiles` directory of
  the cache folder in use. `moss-tts voices` lists whatever is in that directory,
  including profiles from an older revision, so a listing is not proof it loads.

## Consent, provenance and privacy

- Clone only a voice you are entitled to use. Enrolling another person's
  recording needs their informed permission, and that responsibility rests with
  whoever runs the enrollment.
- Everything is local. The CLI downloads models and nothing else; reference audio,
  text and prompt codes are never uploaded.
- A profile is voice identity data. Treat the JSON like a credential and keep it
  out of source control and shared folders others can read.
- The profile keeps a SHA-256 of the source WAV, not the WAV, which is enough to
  confirm whether a candidate file was the one enrolled. Delete a profile by
  deleting its file; nothing else in the cache refers to it.
- `source_format` records the decoded buffer, so it cannot identify the source
  recording's original rate or channel count.

## Worked example

```sh
# 1. One-time model download, 763206246 pinned bytes.
moss-tts download-model
# 2. Enroll a clean 16-bit WAV.
cat > encode.json <<'JSON'
{"protocol":1,"operation":"encode-voice","name":"me",
 "prompt_audio":"/Users/me/Recordings/me-reference.wav",
 "prompt_text":"This is the sentence I recorded for my voice profile."}
JSON
moss-tts encode-voice --request encode.json

# 3. Confirm the profile is listed next to the built-in voices.
moss-tts voices   # expect "enrolled":[{"voice":"me",...}]

# 4. Synthesize with it.
cat > synth.json <<'JSON'
{"protocol":1,"operation":"synthesize","text":"This is spoken in my enrolled voice.",
 "voice":"me","rate":1.0,
 "output":{"mode":"file","file":"/Users/me/Desktop/cloned.wav","overwrite":true}}
JSON
moss-tts synthesize --request synth.json
```

Step 2 failures are usually `prompt_audio_not_found` (wrong path),
`prompt_audio_unsupported` (not a WAV this build decodes), `prompt_audio_invalid`
(no audio frames), `invalid_arguments` (bad profile name) or `model_not_cached`. At
step 4, `voice_not_found` means the name is neither a built-in nor a profile file.
