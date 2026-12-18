# MOSS-TTS Licensing and Notices

A plain inventory of what this repository licenses, bundles and redistributes, and which terms apply where; it is a record of what the repository does, not a legal opinion.

## Scope and status of this document

Every statement below is taken from a file in this repository: `LICENSE`, `cli/Cargo.toml`, `cli/Cargo.lock`, `package.json`, `README.md`, `DESIGN.md`, `AGENTS.md`, `scripts/package_component.py`, `scripts/ci_config.py`, `scripts/ort_runtime.py` and `component/MOSS-TTS/Resources/licenses/`. Where the repository does not record something, this document says so instead of inferring it. Nothing here grants rights, resolves a license question, or substitutes for the upstream terms themselves.

Four reviews are deliberately kept separate, as `DESIGN.md` section 5.4 requires: the component license, the Rust dependency set, the ONNX Runtime library, and the model weights.

## The repository's own license

| Item | Recorded value |
| --- | --- |
| License | MIT |
| Copyright line | `Copyright (c) 2026 Keisuke Miyako` |
| Repository license file | `LICENSE` (MIT text, 21 lines) |
| Package metadata | `package.json` `"license": "MIT"` |
| CLI crate metadata | `cli/Cargo.toml` `license = "MIT"` |
| Packaged copy | `package_component.py` requires the root `LICENSE` and writes it into the component as `Resources/licenses/LICENSE` |

There is one license for the repository; the bundled executable and the 4D component are distributed under it, subject to the third-party terms below.

## Bundled Rust dependencies

`cli/Cargo.toml` declares twelve direct dependencies, every one pinned with an exact `=version` requirement:

| Crate | Pinned version | Role in this CLI |
| --- | --- | --- |
| `ort` | `2.0.0-rc.15` | ONNX Runtime binding (`std`, `ndarray`, `load-dynamic`, `api-23`; no bundled runtime) |
| `clap` | `4.6.10` | Command-line parsing (`derive`) |
| `serde` | `1.0.230` | Request/response serialization (`derive`) |
| `serde_json` | `1.0.157` | JSON parsing and emission |
| `thiserror` | `2.0.21` | Error plumbing |
| `sha2` | `0.11.3` | SHA-256 for model and reference-audio verification |
| `hex` | `0.4.3` | Hex encoding of digests |
| `ureq` | `3.6.0` | Model download HTTP client (`rustls`, `gzip`) |
| `hound` | `3.5.1` | WAV reading and PCM16 writing |
| `fancy-regex` | `0.14.0` | Text normalization rules |
| `unicode-general-category` | `0.6.0` | Character-class queries in the normalizer |
| `rubato` | `5.1.1` | Resampling support |

`cli/Cargo.lock` is committed and pins the whole resolved graph: 127 `name =` package entries, including the direct dependencies above and their transitive dependencies (for example `aws-lc-rs`, `clap_builder`, `rustls` and the `ort` support crates).

The repository does **not** store per-crate license texts for that graph. What it stores is the Rust runtime notice described below, and `AGENTS.md` section 8 states what a reviewer must additionally check: the Rust distribution's `COPYRIGHT-library.html` and applicable third-party notices, and Microsoft's static-CRT redistribution terms for Windows C++. Treat per-crate licenses as reviewed by the maintainer, not by this file.

## The ONNX Runtime library beside the executable

`ort` is configured with `load-dynamic`: no ONNX Runtime code is compiled into `moss-tts`. Instead one shared library ships beside the executable and is loaded at run time from that directory.

| Item | Observed value |
| --- | --- |
| macOS file | `libonnxruntime.1.23.2.dylib` (`component/MOSS-TTS/Resources/bin/macOS/`) |
| Windows files | `onnxruntime.dll` (`Resources/bin/Windows/`, produced by assembly) |
| Version | 1.23.2 |
| Pin record | `package.json` `onnxruntime` block: `url`, `sha256`, `member`, `file` for `macos-universal`, `windows-x64` and `windows-arm64` |
| Upstream | `https://github.com/microsoft/onnxruntime/releases/download/v1.23.2/` archives |
| Extracted and verified by | `scripts/ort_runtime.py` (SHA-256, member name, plain HTTPS, allowed host) |
| Copied into the component by | `scripts/ci_config.py assemble` |

The file names are also hard-coded in `cli/src/engine.rs` (`onnxruntime_name`), so the shipped file name and version must match the executable's expectation.

The repository does not record an ONNX Runtime license text or license name anywhere under `Resources/licenses/`, and this document does not supply one. ONNX Runtime is Microsoft's component and its own license and terms apply to that file independently of this repository's MIT license. `DESIGN.md` section 5.4 lists "ONNX Runtime licensing" as a separate review; no completed review result is recorded in the repository.

## Model weights

The weights are downloaded by the user, never redistributed by this repository.

| Role | Hugging Face repository | Pinned revision | Total size recorded in `cli/src/models.rs` |
| --- | --- | --- | --- |
| TTS | `OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX` | `1a901c370ea95b087bb36ed0b6e227c51c9801ef` | 672,627,411 bytes |
| Codec | `OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX` | `ceff0d0749bfb3fa2d61149794ec6feef0d1e1ae` | 90,578,835 bytes |

`download-model` fetches each file from `https://huggingface.co/<repository>/resolve/<revision>/<file>` and verifies size and SHA-256 before renaming it into the cache. No weights are in the component package, in `Resources/`, or in any release asset.

The upstream terms of those two repositories apply to the weights. `README.md` states this in the notes and limits section, and `DESIGN.md` section 5.4 defines the licensing gate: the source repository is reported as Apache-2.0 while model-card wording about weight redistribution may be stale or unresolved, so the ONNX weights must not be treated as redistributable merely because the source code is Apache-2.0.

The gate itself is still open in the repository. `DESIGN.md` section 17 lists it as verification item **V-02, "Model weight redistribution terms"**, whose required evidence is "Review exact model repository terms; document separately from source license". That review is not recorded as complete anywhere in this repository. The concrete rule that follows is already implemented: weights are not bundled, and they are not described as cleared for commercial redistribution.

## tool4d and 4D itself

Neither is bundled.

| Item | Status in this repository |
| --- | --- |
| 4D (IDE, Server, merged applications) | Separately licensed by its vendor; not present in this repository or in any release asset |
| tool4d | The official free standalone headless tool, downloaded separately into `.tools/` by `python3 scripts/ci_config.py download-tool4d`, pinned by version, URL and SHA-256 in `package.json.tool` |
| Packaging guard | `package_component.py` rejects any component path containing `tool4d.app` or `.tools`, so vendor tooling cannot enter a package |
| Plug-in boundary | This is a CLI-backed component with no `.4DX` plug-in; installing it never satisfies a plug-in installation requirement |

No license activation, serial, or signing credential is required for local unsigned compilation with tool4d; that is independent of the licensing of 4D deployments.

## What each release asset contains

| Asset | Members |
| --- | --- |
| `MOSS-TTS.zip` | The compiled component `.4dbase`: bundled CLI, ONNX Runtime library, `Resources/licenses/` (`LICENSE` plus the Rust notice), icons, documentation |
| `moss-tts-cli-macos-universal.zip` | `moss-tts` and `libonnxruntime.1.23.2.dylib` only (`scripts/cli_release.py` rejects any other member set) |
| `moss-tts-cli-windows-x64.zip`, `moss-tts-cli-windows-arm.zip` | `moss-tts.exe` and `onnxruntime.dll` only |

Because the Rust runtime is statically linked, the sidecar ONNX Runtime library is the only additional shared library in any asset. No asset contains model weights, voice profiles, tool4d, a 4D plug-in, or any 4D runtime.

## Where the notices live in the component

| Path | Content |
| --- | --- |
| `component/MOSS-TTS/Resources/licenses/` | The redistribution notices shipped inside the component |
| `component/MOSS-TTS/Resources/licenses/Rust-LICENSE-MIT.txt` | The only file in that folder: the MIT text with `Copyright (c) The Rust Project Contributors` (25 lines) |
| `Resources/licenses/LICENSE` | Written at package time from the repository root `LICENSE`, replacing any same-named entry |

`package_component.py` enforces the runtime notice: `RUNTIME_NOTICES["rust"] = "Rust-LICENSE-MIT.txt"` and packaging fails if that file is missing, a symlink, or empty. That check proves file presence only; `AGENTS.md` section 8 states plainly that it is not a legal audit.

`Resources/bin/` is generated by `scripts/ci_config.py assemble` and is gitignored, so the notices folder, the `package.json` pins and the Cargo manifest and lockfile are the durable records of what ships.

## Maintainer checklist when a pin changes

- Re-read the upstream terms for the changed component and record the result next to the pin, not in this file alone.
- Update the direct pin in `cli/Cargo.toml`, regenerate `cli/Cargo.lock`, and confirm the resolved package count and versions changed only as intended.
- For an `ort` change, confirm the ONNX Runtime version, the file names in `package.json` `onnxruntime`, `scripts/ort_runtime.py` and `cli/src/engine.rs` (`libonnxruntime.<version>.dylib` / `onnxruntime.dll`) all agree.
- For a model revision change, update the revision string, every file size and every SHA-256 in `cli/src/models.rs`, and re-check the model terms that V-02 leaves open.
- Confirm `Resources/licenses/` still contains the runtime notice the packer requires, and add a notice for any new bundled library, copied code or asset.
- Review the Rust distribution's `COPYRIGHT-library.html` and third-party notices, and Microsoft's static-CRT terms for Windows, before shipping a new toolchain.
- Do not fold model licensing, ONNX Runtime licensing, dependency licensing and the component license into one review, and do not describe any pending item as cleared.

## Claims this repository does not establish

- The license name or license text of ONNX Runtime: only the pinned version and upstream download location are recorded.
- The license of each transitive Rust crate in `cli/Cargo.lock`: the lockfile records versions, not license texts.
- Whether the pinned model weights may be redistributed, and under what terms: V-02 remains an open verification item.
- Whether the 19 language codes accepted by the CLI correspond one-to-one to the upstream claim of 20 languages: `DESIGN.md` section 6.3 and V-08 keep that open.

This document is a record of what the repository currently contains and asserts. It is not a legal opinion, and no statement here should be read as a license grant, a redistribution approval, or a conclusion about upstream terms.
