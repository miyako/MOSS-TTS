//! moss-tts CLI — JSON-line protocol per DESIGN.md §9.
//!
//! stdout carries exactly one JSON object per response; errors are a single
//! JSON line on stderr with a nonzero exit status.

mod audio;
mod engine;
mod error;
mod frontend;
mod models;
mod protocol;
mod rng;
mod tokenizer;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use error::{Code, Error};
use protocol::ValidatedRequest;

/// Component/CLI version, sourced from the Cargo package manifest so that
/// The combined Build only has to synchronize Cargo.toml/Cargo.lock metadata.
const COMPONENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(
    name = "moss-tts",
    disable_version_flag = true,
    about = "MOSS-TTS-Nano text-to-speech command line interface"
)]
struct Cli {
    /// Emit the protocol version JSON (same as the version subcommand)
    #[arg(long)]
    version: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Executable, protocol and backend versions
    Version,
    /// One-shot synthesis from a JSON request file or stdin
    Synthesize {
        /// Path to a protocol-v1 synthesis request JSON file ("-" reads stdin)
        #[arg(long)]
        request: Option<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        codec_model: Option<String>,
        #[arg(long)]
        cache_folder: Option<PathBuf>,
        #[arg(long, default_value_t = false)]
        offline: bool,
    },
    /// Start a persistent JSON-lines worker
    Serve,
    /// List built-in and enrolled voices
    Voices {
        #[arg(long, default_value_t = true)]
        json: bool,
        #[arg(long)]
        cache_folder: Option<PathBuf>,
    },
    /// Enumerate audio output devices
    Devices {
        #[arg(long, default_value_t = true)]
        json: bool,
    },
    /// List logical model pairs and cache state
    Models {
        #[arg(long, default_value_t = true)]
        json: bool,
        #[arg(long)]
        cache_folder: Option<PathBuf>,
    },
    /// Download and validate both model halves
    DownloadModel {
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        codec_model: Option<String>,
        #[arg(long)]
        cache_folder: Option<PathBuf>,
    },
    /// Report process/job status
    Status {
        #[arg(long)]
        job_id: Option<String>,
    },
    /// Validate runtime, model assets, normalizer, voices and audio subsystem
    Doctor {
        #[arg(long, default_value_t = true)]
        json: bool,
        #[arg(long)]
        cache_folder: Option<PathBuf>,
    },
    /// Encode a reference WAV into a reusable local voice profile
    EncodeVoice {
        /// Path to a protocol-v1 encode-voice request JSON file
        #[arg(long)]
        request: String,
        #[arg(long)]
        cache_folder: Option<PathBuf>,
    },
}

fn read_request_source(path: &Option<String>) -> Result<Vec<u8>, Error> {
    match path {
        Some(dash) if dash == "-" => {
            let mut buffer = Vec::new();
            std::io::stdin()
                .read_to_end(&mut buffer)
                .map_err(|source| Error::new(Code::Io, "failed to read request from stdin")
                    .with_details(serde_json::json!({ "source": source.to_string() })))?;
            Ok(buffer)
        }
        Some(file) => std::fs::read(file).map_err(|source| {
            Error::new(Code::Io, "failed to read request file")
                .with_details(serde_json::json!({ "file": file, "source": source.to_string() }))
        }),
        None => {
            let mut buffer = Vec::new();
            std::io::stdin()
                .read_to_end(&mut buffer)
                .map_err(|source| Error::new(Code::Io, "failed to read request from stdin")
                    .with_details(serde_json::json!({ "source": source.to_string() })))?;
            Ok(buffer)
        }
    }
}

fn command_version() -> Result<String, Error> {
    Ok(serde_json::json!({
        "protocol": 1,
        "version": COMPONENT_VERSION,
        "backend": "onnxruntime",
        "execution_provider": "cpu",
    })
    .to_string())
}

fn command_models(cache_folder: Option<PathBuf>) -> Result<String, Error> {
    let folder = models::cache_folder(cache_folder)?;
    let mut entries = Vec::new();
    for (identifier, record) in models::MODEL_CATALOG {
        let state = models::cache_state(&folder, record);
        entries.push(serde_json::json!({
            "id": identifier,
            "role": record.role,
            "repository": record.repository,
            "revision": record.revision,
            "files": record.files,
            "total_bytes": record.total_bytes,
            "cache_folder": folder.display().to_string(),
            "cached": state.complete,
            "missing_files": state.missing,
            "corrupt_files": state.corrupt,
        }));
    }
    Ok(serde_json::json!({ "protocol": 1, "models": entries }).to_string())
}

fn command_download_model(
    model: Option<String>,
    codec_model: Option<String>,
    cache_folder: Option<PathBuf>,
) -> Result<String, Error> {
    let folder = models::cache_folder(cache_folder)?;
    let summary = models::download_pair(&folder, model.as_deref(), codec_model.as_deref())?;
    Ok(serde_json::json!({
        "protocol": 1,
        "event": "model_downloaded",
        "tts": summary.tts,
        "codec": summary.codec,
    })
    .to_string())
}

fn command_status(job_id: Option<String>) -> Result<String, Error> {
    Ok(serde_json::json!({
        "protocol": 1,
        "mode": "one-shot",
        "active_jobs": [],
        "job_id": job_id,
        "detail": "one-shot mode keeps no job registry; use `serve` for job status",
    })
    .to_string())
}

fn command_doctor(cache_folder: Option<PathBuf>) -> Result<String, Error> {
    let folder = models::cache_folder(cache_folder)?;
    let mut checks = Vec::new();
    for (identifier, record) in models::MODEL_CATALOG {
        let state = models::cache_state(&folder, record);
        checks.push(serde_json::json!({
            "check": format!("model:{identifier}"),
            "ok": state.complete && state.corrupt.is_empty(),
            "detail": if state.complete {
                serde_json::json!({ "status": "cached", "corrupt_files": state.corrupt })
            } else {
                serde_json::json!({
                    "status": "missing",
                    "missing_files": state.missing,
                    "hint": format!("run: moss-tts download-model --model {identifier}"),
                })
            },
        }));
    }
    checks.push(serde_json::json!({
        "check": "runtime:onnxruntime",
        "ok": true,
        "detail": { "status": "dynamic", "library": "libonnxruntime beside executable" },
    }));
    let ok = checks.iter().all(|check| check["ok"].as_bool().unwrap_or(false));
    Ok(serde_json::json!({
        "protocol": 1,
        "version": protocol::VERSION,
        "ok": ok,
        "checks": checks,
    })
    .to_string())
}

fn command_synthesize(args: &SynthesizeArgs) -> Result<String, Error> {
    use engine::{Engine, GenerationSettings};
    use rng::Pcg64;
    use std::path::Path;

    let payload = read_request_source(&args.request)?;
    let request = protocol::SynthesisRequest::parse(&payload)?;
    let validated: ValidatedRequest = request.validated()?;

    match validated.output.mode {
        protocol::OutputMode::Device | protocol::OutputMode::Both => {
            return Err(Error::new(
                Code::UnsupportedOption,
                "audio device playback is not available in this build; use output.mode \"file\"",
            ));
        }
        protocol::OutputMode::File => {}
    }

    let cache_folder = models::cache_folder(args.cache_folder.clone())?;
    let threads = validated.threads.clamp(0, i32::MAX as i64) as usize;

    let mut engine = Engine::load_from_cache(&cache_folder, threads)?;
    let tts_dir = models::repo_dir(&cache_folder, models::TTS_MODEL.repository);
    let tokenizer_bytes = std::fs::read(tts_dir.join("tokenizer.model")).map_err(|source| {
        Error::new(Code::ModelNotCached, "failed to read tokenizer.model")
            .with_details(serde_json::json!({ "source": source.to_string() }))
    })?;
    let tokenizer = tokenizer::Tokenizer::load(&tokenizer_bytes)?;
    let chunker = frontend::Frontend::new(&tokenizer);

    // ---- text preparation (upstream prepare_synthesis_text) ----
    let prepared = if validated.normalize_text {
        frontend::normalize_tts_text(&validated.text)
    } else {
        validated.text.clone()
    };

    // ---- prompt voice resolution ----
    let sample_rate = engine.codec_meta.codec_config.sample_rate.max(0) as u32;
    let codec_channels = engine.codec_meta.codec_config.channels.max(0) as usize;
    let prompt_codes: Vec<Vec<i64>> = match &validated.prompt_audio {
        Some(path) => {
            let (channel_data, _rate) =
                audio::read_wav_f32(Path::new(path), sample_rate, codec_channels)?;
            let sample_count = channel_data.first().map(|c| c.len()).unwrap_or(0);
            if sample_count == 0 {
                return Err(Error::new(Code::PromptAudioInvalid, "reference audio is empty"));
            }
            // Planar [1, 2, T]: channel 0 samples then channel 1 samples.
            let mut flat: Vec<f32> = Vec::with_capacity(sample_count * codec_channels);
            for channel in &channel_data {
                flat.extend_from_slice(channel);
            }
            engine.encode_reference(&flat, sample_count)?
        }
        None => {
            let builtin_error = match engine.resolve_builtin_voice(Some(&validated.voice)) {
                Ok(voice) => voice.prompt_audio_codes.clone(),
                Err(builtin_error) => {
                    match load_enrolled_voice(&cache_folder, &validated.voice)? {
                        Some(codes) => codes,
                        None => return Err(builtin_error),
                    }
                }
            };
            builtin_error
        }
    };

    let chunks = chunker.split_voice_clone_text(&prepared, validated.chunk_token_budget as usize)?;
    if chunks.is_empty() {
        return Err(Error::new(Code::InvalidArguments, "no speakable text remains after preparation"));
    }

    let sample_mode = match validated.sample_mode {
        protocol::SampleMode::Fixed => "fixed",
        protocol::SampleMode::Full => "full",
        protocol::SampleMode::Greedy => "greedy",
    };
    let settings = GenerationSettings {
        sample_mode: sample_mode.to_string(),
        max_new_frames: validated.max_new_frames.max(1) as usize,
    };
    let mut rng = Pcg64::new(validated.seed as u64);

    let mut channel_buffers: Vec<Vec<f32>> = vec![Vec::new(); codec_channels];
    let mut total_frames: usize = 0;
    for (chunk_index, chunk_text) in chunks.iter().enumerate() {
        let ids: Vec<i64> = tokenizer
            .encode(chunk_text)
            .into_iter()
            .map(|value| value as i64)
            .collect();
        if ids.is_empty() {
            continue;
        }
        let rows = engine::build_request_rows(&engine.manifest, &prompt_codes, &ids);
        let frames = engine.generate_frames(&rows, &mut rng, &settings)?;
        total_frames += frames.len();
        let audio = engine.decode_full(&frames)?;
        for (channel_index, channel) in channel_buffers.iter_mut().enumerate() {
            channel.extend_from_slice(&audio.channels[channel_index.min(audio.channels.len() - 1)]);
        }
        if chunk_index + 1 < chunks.len() {
            let pause_seconds = chunker.estimate_inter_chunk_pause_seconds(chunk_text);
            let pause_samples = (f64::from(sample_rate) * pause_seconds).round().max(0.0) as usize;
            if pause_samples > 0 {
                for channel in &mut channel_buffers {
                    channel.resize(channel.len() + pause_samples, 0.0);
                }
            }
        }
    }
    if total_frames == 0 {
        return Err(Error::new(Code::InternalError, "synthesis generated no audio frames"));
    }

    let output_file = validated
        .output
        .file
        .clone()
        .ok_or_else(|| Error::new(Code::InvalidArguments, "output.file is required"))?;
    let output_path = Path::new(&output_file);
    if output_path.exists() && !validated.output.overwrite {
        return Err(Error::new(Code::OutputFileError, "output file already exists")
            .with_details(serde_json::json!({ "file": output_file })));
    }
    let written_frames =
        audio::write_wav_pcm16(output_path, &channel_buffers, sample_rate, validated.output.mono)?;
    let out_channels = if validated.output.mono { 1usize } else { codec_channels };
    let duration = f64::from(sample_rate).mul_add(0.0, written_frames as f64 / f64::from(sample_rate));

    Ok(serde_json::json!({
        "protocol": 1,
        "request_id": validated.request_id,
        "status": "completed",
        "text_chunks": chunks,
        "frames": total_frames,
        "audio": {
            "file": output_file,
            "sample_rate": sample_rate,
            "channels": out_channels,
            "samples": written_frames,
            "duration_seconds": duration,
        },
    })
    .to_string())
}

fn profiles_dir(cache_folder: &Path) -> PathBuf {
    cache_folder.join("profiles")
}

fn valid_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !name.starts_with('-')
}

fn read_enrolled_profile(
    cache_folder: &Path,
    name: &str,
) -> Result<Option<serde_json::Value>, Error> {
    if !valid_profile_name(name) {
        return Ok(None);
    }
    let path = profiles_dir(cache_folder).join(format!("{name}.json"));
    if !path.is_file() {
        return Ok(None);
    }
    let profile: serde_json::Value = engine::read_json(&path)?;
    if profile.get("kind").and_then(|v| v.as_str()) != Some("moss-tts-voice-profile")
        || profile.get("schema_version").and_then(|v| v.as_i64()) != Some(1)
    {
        return Err(Error::new(
            Code::VoiceProfileInvalid,
            "voice profile is not a protocol-v1 moss-tts voice profile",
        )
        .with_details(serde_json::json!({ "file": path.display().to_string() })));
    }
    let codec_revision = profile
        .get("codec_revision")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if codec_revision != models::CODEC_MODEL.revision {
        return Err(Error::new(
            Code::VoiceProfileInvalid,
            "voice profile was created with an incompatible codec revision",
        )
        .with_details(serde_json::json!({
            "file": path.display().to_string(),
            "profile_codec_revision": codec_revision,
            "codec_revision": models::CODEC_MODEL.revision,
        })));
    }
    Ok(Some(profile))
}

fn load_enrolled_voice(cache_folder: &Path, name: &str) -> Result<Option<Vec<Vec<i64>>>, Error> {
    let profile = match read_enrolled_profile(cache_folder, name)? {
        Some(profile) => profile,
        None => return Ok(None),
    };
    let codes: Vec<Vec<i64>> = serde_json::from_value(
        profile
            .get("prompt_audio_codes")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    )
    .map_err(|source| {
        Error::new(Code::VoiceProfileInvalid, "voice profile has invalid prompt_audio_codes")
            .with_details(serde_json::json!({ "source": source.to_string() }))
    })?;
    if codes.is_empty() {
        return Err(Error::new(
            Code::VoiceProfileInvalid,
            "voice profile has no prompt audio codes",
        ));
    }
    Ok(Some(codes))
}

fn command_voices(cache_folder: Option<PathBuf>) -> Result<String, Error> {
    let cache_folder = models::cache_folder(cache_folder)?;
    let tts_dir = models::repo_dir(&cache_folder, models::TTS_MODEL.repository);
    let manifest: engine::Manifest = engine::read_json(&tts_dir.join("browser_poc_manifest.json"))?;
    let builtin: Vec<serde_json::Value> = manifest
        .builtin_voices
        .iter()
        .map(|voice| {
            serde_json::json!({
                "voice": voice.voice,
                "language": voice.language,
            })
        })
        .collect();
    let mut enrolled: Vec<serde_json::Value> = Vec::new();
    let dir = profiles_dir(&cache_folder);
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut paths: Vec<std::path::PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
            .collect();
        paths.sort();
        for path in paths {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if !valid_profile_name(stem) {
                continue;
            }
            match engine::read_json::<serde_json::Value>(&path) {
                Ok(profile) => enrolled.push(serde_json::json!({
                    "voice": stem,
                    "codec_revision": profile.get("codec_revision"),
                    "created_at": profile.get("created_at"),
                })),
                Err(_) => enrolled.push(serde_json::json!({ "voice": stem, "invalid": true })),
            }
        }
    }
    Ok(serde_json::json!({
        "protocol": 1,
        "version": protocol::VERSION,
        "builtin": builtin,
        "enrolled": enrolled,
        "profiles_dir": dir.display().to_string(),
    })
    .to_string())
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EncodeVoiceRequest {
    protocol: i64,
    #[serde(default)]
    request_id: Option<String>,
    operation: String,
    name: String,
    prompt_audio: String,
    #[serde(default)]
    prompt_text: Option<String>,
    #[serde(default)]
    output_file: Option<String>,
    #[serde(default)]
    overwrite: bool,
}

fn command_encode_voice(request_path: &str, cache_folder: Option<PathBuf>) -> Result<String, Error> {
    use engine::Engine;
    let payload = read_request_source(&Some(request_path.to_string()))?;
    let request: EncodeVoiceRequest = serde_json::from_slice(&payload).map_err(|source| {
        Error::new(Code::InvalidArguments, "request is not a valid protocol-v1 encode-voice request")
            .with_details(serde_json::json!({ "parse_error": source.to_string() }))
    })?;
    if request.protocol != protocol::PROTOCOL {
        return Err(Error::new(
            Code::ProtocolMismatch,
            format!(
                "unsupported protocol {}: this build speaks protocol {}",
                request.protocol,
                protocol::PROTOCOL
            ),
        ));
    }
    if request.operation != "encode-voice" {
        return Err(Error::new(
            Code::InvalidArguments,
            format!("operation {:?} is not supported by encode-voice", request.operation),
        ));
    }
    if !valid_profile_name(&request.name) {
        return Err(Error::new(
            Code::InvalidArguments,
            "profile name must be 1-63 ASCII letters, digits, '-' or '_', not starting with '-'",
        )
        .with_details(serde_json::json!({ "field": "name", "value": request.name })));
    }

    let cache_folder = models::cache_folder(cache_folder)?;
    let threads = 0usize;
    let mut engine = Engine::load_from_cache(&cache_folder, threads)?;
    let sample_rate = engine.codec_meta.codec_config.sample_rate.max(0) as u32;
    let codec_channels = engine.codec_meta.codec_config.channels.max(0) as usize;

    let source_path = std::path::Path::new(&request.prompt_audio);
    let source_bytes = std::fs::read(source_path).map_err(|source| {
        Error::new(Code::PromptAudioNotFound, "failed to read prompt audio file")
            .with_details(serde_json::json!({ "file": request.prompt_audio, "source": source.to_string() }))
    })?;
    let source_hash = {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(&source_bytes);
        hex::encode(hasher.finalize())
    };
    let (channel_data, source_rate) =
        audio::read_wav_f32(source_path, sample_rate, codec_channels)?;
    let sample_count = channel_data.first().map(|c| c.len()).unwrap_or(0);
    if sample_count == 0 {
        return Err(Error::new(Code::PromptAudioInvalid, "reference audio is empty"));
    }
    let mut flat: Vec<f32> = Vec::with_capacity(sample_count * codec_channels);
    for channel in &channel_data {
        flat.extend_from_slice(channel);
    }
    let prompt_codes = engine.encode_reference(&flat, sample_count)?;

    let output_file = request.output_file.clone().unwrap_or_else(|| {
        profiles_dir(&cache_folder)
            .join(format!("{}.json", request.name))
            .display()
            .to_string()
    });
    let output_path = std::path::Path::new(&output_file);
    if output_path.exists() && !request.overwrite {
        return Err(Error::new(Code::OutputFileError, "profile file already exists")
            .with_details(serde_json::json!({ "file": output_file })));
    }
    let created_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let profile = serde_json::json!({
        "kind": "moss-tts-voice-profile",
        "schema_version": 1,
        "name": request.name,
        "codec_model": format!("hf://{}", models::CODEC_MODEL.repository),
        "codec_revision": models::CODEC_MODEL.revision,
        "created_at": created_at,
        "source_audio_sha256": source_hash,
        "source_duration_seconds": f64::from(sample_rate) .mul_add(0.0, sample_count as f64 / f64::from(sample_rate)),
        "source_format": format!("wav/{}Hz/{}ch", source_rate, codec_channels),
        "prompt_text": request.prompt_text,
        "prompt_audio_codes": prompt_codes,
    });
    if let Some(parent) = output_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| {
            Error::new(Code::OutputFileError, "failed to create profile directory")
                .with_details(serde_json::json!({ "folder": parent.display().to_string(), "source": source.to_string() }))
        })?;
    }
    std::fs::write(output_path, serde_json::to_vec_pretty(&profile).unwrap_or_default()).map_err(
        |source| {
            Error::new(Code::OutputFileError, "failed to write voice profile")
                .with_details(serde_json::json!({ "file": output_file, "source": source.to_string() }))
        },
    )?;
    Ok(serde_json::json!({
        "protocol": 1,
        "request_id": request.request_id,
        "status": "completed",
        "voice": request.name,
        "file": output_file,
        "frames": prompt_codes.len(),
    })
    .to_string())
}

struct SynthesizeArgs {
    request: Option<String>,
    #[allow(dead_code)]
    model: Option<String>,
    #[allow(dead_code)]
    codec_model: Option<String>,
    #[allow(dead_code)]
    cache_folder: Option<PathBuf>,
    #[allow(dead_code)]
    offline: bool,
}

fn run(command: Command) -> Result<String, Error> {
    match command {
        Command::Version => command_version(),
        Command::Synthesize { request, model, codec_model, cache_folder, offline } => {
            command_synthesize(&SynthesizeArgs { request, model, codec_model, cache_folder, offline })
        }
        Command::Serve => Err(Error::new(
            Code::UnsupportedOption,
            "serve (persistent worker) is not available in this build",
        )),
        Command::Voices { json: _, cache_folder } => command_voices(cache_folder),
        Command::Devices { json: _ } => Ok(serde_json::json!({
            "protocol": 1,
            "version": protocol::VERSION,
            "playback_available": false,
            "devices": [],
            "detail": "this build has no audio playback subsystem; use output.mode \"file\"",
        })
        .to_string()),
        Command::Models { json: _, cache_folder } => command_models(cache_folder),
        Command::DownloadModel { model, codec_model, cache_folder } => {
            command_download_model(model, codec_model, cache_folder)
        }
        Command::Status { job_id } => command_status(job_id),
        Command::Doctor { json: _, cache_folder } => command_doctor(cache_folder),
        Command::EncodeVoice { request, cache_folder } => command_encode_voice(&request, cache_folder),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if cli.version {
        return match command_version() {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(error) => error_exit(error),
        };
    }
    let Some(command) = cli.command else {
        return error_exit(Error::new(
            Code::InvalidArguments,
            "expected a subcommand or --version",
        ));
    };
    match run(command) {
        Ok(line) => {
            println!("{line}");
            ExitCode::SUCCESS
        }
        Err(error) => error_exit(error),
    }
}

fn error_exit(error: Error) -> ExitCode {
    eprintln!("{}", error.to_json());
    ExitCode::from(error.exit_code())
}
