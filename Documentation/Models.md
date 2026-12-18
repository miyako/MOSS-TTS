# Models

The pinned ONNX model pairs that `moss-tts` runs, where they are cached, how integrity is checked, and the redistribution position.

## The two model pairs

Synthesis needs two separate ONNX repositories: a text-to-speech pair and an
audio-tokenizer codec pair. Both are pinned to immutable commits in
`cli/src/models.rs`, the single source of truth for the identifiers, revisions,
file lists, sizes and hashes reproduced below.

| Role | Identifier | Hugging Face repository | Pinned revision | Files | Recorded size |
| --- | --- | --- | --- | --- | --- |
| TTS | `moss-tts-nano-100m` | `OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX` | `1a901c370ea95b087bb36ed0b6e227c51c9801ef` | 10 | 672627411 bytes |
| Codec | `moss-audio-tokenizer-nano` | `OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX` | `ceff0d0749bfb3fa2d61149794ec6feef0d1e1ae` | 6 | 90578835 bytes |

Both halves are required: a cache holding only the TTS pair is reported as
incomplete, and `synthesize` fails with `model_not_cached`.

Every download URL is built as
`https://huggingface.co/{repository}/resolve/{revision}/{path}`, so a request names
a commit, never a branch, and there is no `main` fallback. The revision is reported
by `models` and `download-model` and written into voice profiles, but it is not a
path component: a cache folder holds one copy of each repository, at the revision
its binary was built for.

## TTS pair files

`OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX` at revision
`1a901c370ea95b087bb36ed0b6e227c51c9801ef`:

| File | Bytes | SHA-256 |
| --- | --- | --- |
| `browser_poc_manifest.json` | 503354 | `097d80e993dc29f0bae427590b4f77084a161cb578b50d82c29f455d5faa9eee` |
| `tts_browser_onnx_meta.json` | 4487 | `3edf25232dcd0af3d061c837e9a968a39e2f8592e06777d740503c4f2244f95c` |
| `tokenizer.model` | 470897 | `c353ee1479b536bf414c1b247f5542b6607fb8ae91320e5af1781fee200fddff` |
| `moss_tts_prefill.onnx` | 283305 | `d56126dcd0574c2f15d98fc6b35eda68d0386b5bd9c5e38e28548d6f2ea8f3db` |
| `moss_tts_global_shared.data` | 440813568 | `bce8312c3df6a44545302cae229b61054fe0672e0b252ba59cba47adeed831dc` |
| `moss_tts_decode_step.onnx` | 291483 | `698cbc2fc1c2feca16e5895614ed52bbb32ded10f236c076f477b2e69abf32d8` |
| `moss_tts_local_decoder.onnx` | 49231 | `51aa754301b38550a5f9adda0ad93bd3dc95819afb511e6dcabf4a90b345a454` |
| `moss_tts_local_cached_step.onnx` | 53685 | `aa9035fefc1c138a951a8bcfc0374fb03a25f1ece67f7f7f53bce349b84a1dd5` |
| `moss_tts_local_fixed_sampled_frame.onnx` | 471262 | `40cdb00efc171c450cf91468e01429caa41b0252222cd308e978f58fe354afa8` |
| `moss_tts_local_shared.data` | 229678080 | `bae7782032c0fb12490ab42afe009f87ae6c75a0f0596fc7b5c08e4d5ee93916` |

## Codec pair files

`OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX` at revision
`ceff0d0749bfb3fa2d61149794ec6feef0d1e1ae`:

| File | Bytes | SHA-256 |
| --- | --- | --- |
| `codec_browser_onnx_meta.json` | 17036 | `3e291c883bb7d11ff2fe8e964e3e495519760358859f35c951254c7741592731` |
| `moss_audio_tokenizer_encode.onnx` | 815775 | `eadea4a645abdcf98714c7aead122ee2ce7da6e080f9f80b977cd1ca8e19473a` |
| `moss_audio_tokenizer_encode.data` | 44507136 | `aa751265b2bab2887eac224484546b194875aa7494b607115439b3dc6b228a2c` |
| `moss_audio_tokenizer_decode_full.onnx` | 681902 | `0fbbafe3fd4afa2a019af5c5ced204af6e2d1db044fa40f021525d2aee95b4ac` |
| `moss_audio_tokenizer_decode_shared.data` | 44198912 | `e69d52e0f4e84ca27850557ee54face46632d3a5a16c89bd246c7c408466dcad` |
| `moss_audio_tokenizer_decode_step.onnx` | 351400 | `9527c86a29e1837edec1f74db57d5eeaadb3a715af3382703566460afed25855` |

## Sizes

| Quantity | Bytes | Approximate |
| --- | --- | --- |
| TTS pair, recorded `total_bytes` | 672627411 | 641.5 MiB |
| Codec pair, recorded `total_bytes` | 90578835 | 86.4 MiB |
| Both pairs, recorded totals | 763206246 | 727.9 MiB |

The recorded totals do not equal the sum of the per-file `size` fields: the TTS
record is 8059 bytes larger than its ten files, the codec record 6674 bytes larger
than its six. `cli/src/models.rs` does not explain the difference, so
treat `total_bytes` as a reported catalogue value and the per-file sizes as the
values enforced. `README.md` says "about 746 MB", matching neither figure.

## Cache folder

Resolution order (`cli/src/models.rs`, `cache_folder`): `--cache-folder` on the CLI
or `options.cacheFolder` from 4D; else a non-blank `MOSS_TTS_CACHE`; else the
platform cache directory with `moss-tts/models` appended.

| Platform | Default cache folder |
| --- | --- |
| macOS | `~/Library/Caches/moss-tts/models` |
| Windows | `%LOCALAPPDATA%\moss-tts\models`, falling back to `%USERPROFILE%\AppData\Local\moss-tts\models` |
| Other Unix | `$XDG_CACHE_HOME/moss-tts/models`, falling back to `~/.cache/moss-tts/models` |

## Cache layout

The `owner/repo` identifier is joined as two separate path components using the
platform separator, so Windows paths use backslashes consistently. Each repository
directory is flat: every pinned file sits inside it, with no revision subdirectory.

| Path (under the cache folder) | Contents |
| --- | --- |
| `OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX/` | The ten TTS files |
| `OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX/` | The six codec files |
| `profiles/<name>.json` | Enrolled voice profiles, see `Documentation/VoiceCloning.md` |
| `<file>.part` | A download in progress, renamed into place once its size matches |

```sh
# macOS
~/Library/Caches/moss-tts/models/OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX/
~/Library/Caches/moss-tts/models/OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX/
# Windows
%LOCALAPPDATA%\moss-tts\models\OpenMOSS-Team\MOSS-TTS-Nano-100M-ONNX\
%LOCALAPPDATA%\moss-tts\models\OpenMOSS-Team\MOSS-Audio-Tokenizer-Nano-ONNX\
```

Voice profiles live inside the model cache folder, not a separate data directory;
`Documentation/VoiceCloning.md` describes the format.

## Downloading

```sh
moss-tts download-model
moss-tts download-model --model moss-tts-nano-100m --codec-model moss-audio-tokenizer-nano
moss-tts download-model --cache-folder /Volumes/Shared/moss-cache
```

Behaviour in `download_model` and `fetch_file`:

- Both halves are processed in one run, TTS first, then codec.
- An existing file is skipped only when its size and SHA-256 both match; a size
  mismatch is logged as `incomplete`, a hash mismatch as `corrupt`, and both are
  re-downloaded.
- Bytes stream into `<file>.part` through a 256 KiB buffer; progress lines go to
  stderr every 100 MiB, and the final rename stays inside the same folder.
- A streamed byte count that differs from the pinned size removes the partial
  file and fails with `checksum_mismatch`; a non-200 response fails with
  `network_error`. The connect timeout is 30 seconds.
- Requests carry no credentials, only a `moss-tts/<version>` user agent, so gated
  repositories are unsupported. stdout receives one JSON object; human-readable
  progress goes to stderr.

## Integrity verification

| Stage | What is checked |
| --- | --- |
| After each download | Size while streaming, then SHA-256 on disk; a mismatch deletes the file and fails with `checksum_mismatch` |
| `models`, `doctor` | File presence and exact byte size per record, no hashing |
| `status` | Nothing: it reports one-shot mode, keeps no job registry and takes no cache argument |

`cache_state` is deliberately a cheap presence and size check, so a file with the
right size but the wrong bytes is not detected; run `download-model` again to
re-hash that pair and repair it. The comment above `cache_state` mentions
`doctor --verify`, but no such flag exists in this build. `README.md` says
`moss-tts status` verifies the cache: it does not, so use `moss-tts models` for
presence and size and `moss-tts download-model` for hashes.

## Which files each command needs

| Command | Required model files |
| --- | --- |
| `moss-tts --version`, `moss-tts devices` | None |
| `moss-tts status` | None, it never touches the cache |
| `moss-tts models`, `moss-tts doctor` | None; they report missing and short files |
| `moss-tts voices` | TTS `browser_poc_manifest.json` |
| `moss-tts synthesize` | All ten TTS and all six codec files, at the pinned size |
| `moss-tts encode-voice` | The same sixteen files, because it loads the full engine to reach the codec encoder |

How the files are consumed once loaded: `Engine::load` opens `moss_tts_prefill.onnx`,
`moss_tts_decode_step.onnx`, `moss_tts_local_decoder.onnx`, `moss_tts_local_cached_step.onnx`,
`moss_tts_local_fixed_sampled_frame.onnx`, `moss_audio_tokenizer_encode.onnx` and
`moss_audio_tokenizer_decode_full.onnx`, with external weights from the two
`_shared.data` files and `moss_audio_tokenizer_encode.data`. The three metadata
JSON files supply graph names, tensor names and the codec sample rate and channel
count, so none are hard-coded. `tokenizer.model` is read by `synthesize` only;
`moss_audio_tokenizer_decode_step.onnx` is downloaded but never opened, because
this build decodes with `decode_full` only.

## Output shapes

`moss-tts models` (the `files` array lists every file; one is shown):

```json
{"protocol":1,"models":[{"id":"moss-tts-nano-100m","role":"tts",
  "repository":"OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX",
  "revision":"1a901c370ea95b087bb36ed0b6e227c51c9801ef",
  "files":[{"path":"tokenizer.model","size":470897,"sha256":"c353ee..."}],
  "total_bytes":672627411,"cached":false,
  "missing_files":["tokenizer.model"],"corrupt_files":[]}]}
```

`moss-tts download-model` returns
`{protocol:1, event:"model_downloaded", tts:{id, repository, revision, files:[{path, size, sha256, downloaded}]}, codec:{...}}`,
where `downloaded` is false for files already correct. `moss-tts doctor` returns
`{protocol, version, ok, checks:[{check, ok, detail}]}` with one `model:<identifier>`
check per pair plus `runtime:onnxruntime`; its exit status is 0 even when a check
fails, so inspect `ok` and `checks`.

## Weights are not shipped

The component package contains the `moss-tts` executable and the ONNX Runtime
shared library under `Resources/bin/<platform>/`, and no model weights; they are
fetched once per machine by `download-model`.

Licensing position, per `DESIGN.md` section 5.4 and register item V-02:

- The upstream source repositories are reported as Apache-2.0. That does not
  establish redistribution terms for the ONNX weights.
- Weight redistribution terms have not been reviewed and verified for these
  pinned revisions. Do not describe the weights as cleared for redistribution.
- The default distribution bundles no weights, and the code exposes the
  repository, revision and per-file hashes so a cache can be audited.
- Model licensing, ONNX Runtime licensing, dependency licensing and the
  component's own MIT licence are four separate reviews.
  `Documentation/Licensing.md` records the state of that review.

## Alternate model identifiers

`resolve_model` accepts, for `--model` and `--codec-model` on `download-model`:

- `moss-tts-nano-100m` and `moss-audio-tokenizer-nano`, with an optional `hf://`
  prefix.
- `default`, or an omitted flag, which selects the TTS pair for `--model` and the
  codec pair for `--codec-model`.
- Nothing else: an unknown identifier fails with `invalid_arguments`, and the
  error details list the known identifiers.

Two cautions:

- Both flags resolve against the same two-entry catalogue, so
  `--codec-model moss-tts-nano-100m` resolves to the TTS record and downloads it
  a second time under its own directory. Use the role-appropriate identifier.
- Only `download-model` honours these identifiers. A `synthesize` request has
  `model` and `codec_model` fields, but `validate_model_id` accepts only the two
  pinned `hf://` names or an existing local directory, and `command_synthesize`
  loads the cached default pair regardless. There is no working request-level
  switch between pairs in this build; the 4D `model` and `codecModel` options
  reach the same fields.

## Relationship to upstream LFS object ids

The module documentation in `cli/src/models.rs` states that each file is verified
against its pinned SHA-256, "(the LFS OID)". For content stored through Git LFS
with the sha256 algorithm, the advertised object id is the SHA-256 of the
content, so the 64-hex values above are the strings an LFS-aware client reports.

The CLI only compares SHA-256 content digests. It never reads upstream object ids
and does not distinguish LFS objects from plain Git blobs, so the OID equivalence
is a property of upstream storage, not something this build validates.
