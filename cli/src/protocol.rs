//! Protocol-v1 request schema, output options and event payloads (DESIGN.md §9).
//!
//! Unknown fields are rejected: a released build must fail loudly on inputs it
//! does not understand rather than silently ignoring them.

use serde::{Deserialize, Serialize};

pub const PROTOCOL: i64 = 1;

pub const LANGUAGES: &[&str] = &[
    "zh", "en", "de", "es", "fr", "ja", "it", "hu", "ko", "ru", "fa", "ar", "pl", "pt", "cs", "da",
    "sv", "el", "tr",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SampleMode {
    Fixed,
    Full,
    Greedy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum OutputMode {
    File,
    Device,
    Both,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PartialFilePolicy {
    #[default]
    Keep,
    Delete,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputOptions {
    pub mode: OutputMode,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub mono: bool,
    #[serde(default)]
    pub overwrite: bool,
    #[serde(default)]
    pub partial_file_policy: PartialFilePolicy,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SynthesisRequest {
    pub protocol: i64,
    #[serde(default)]
    pub request_id: Option<String>,
    pub operation: String,
    pub text: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub codec_model: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub voice: Option<String>,
    #[serde(default)]
    pub prompt_audio: Option<String>,
    #[serde(default)]
    pub prompt_text: Option<String>,
    #[serde(default)]
    pub execution_provider: Option<String>,
    #[serde(default)]
    pub threads: Option<i64>,
    #[serde(default)]
    pub quantization: Option<String>,
    #[serde(default)]
    pub sample_mode: Option<SampleMode>,
    #[serde(default)]
    pub seed: Option<i64>,
    #[serde(default)]
    pub max_new_frames: Option<i64>,
    #[serde(default)]
    pub chunk_token_budget: Option<i64>,
    #[serde(default)]
    pub normalize_text: bool,
    pub rate: f64,
    pub output: OutputOptions,
}

pub const DEFAULT_MODEL: &str = "hf://OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX";
pub const DEFAULT_CODEC_MODEL: &str = "hf://OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX";
pub const DEFAULT_TTS_REPO: &str = "OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX";
pub const DEFAULT_CODEC_REPO: &str = "OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX";

/// Executable/component version, shared by `--version` and responses.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

impl SynthesisRequest {
    /// Parse a protocol-v1 request from raw JSON bytes.
    pub fn parse(payload: &[u8]) -> crate::error::Result<SynthesisRequest> {
        serde_json::from_slice(payload).map_err(|source| {
            use crate::error::{Code, Error};
            Error::new_with_details(
                Code::InvalidArguments,
                "request is not a valid protocol-v1 synthesis request",
                serde_json::json!({ "parse_error": source.to_string() }),
            )
        })
    }

    /// Validate every field that has fixed allowed values in protocol v1.
    /// Returns the effective settings plus normalized pieces for the engine.
    pub fn validated(&self) -> crate::error::Result<ValidatedRequest> {
        use crate::error::{Code, Error};
        if self.protocol != PROTOCOL {
            return Err(Error::new(
                Code::ProtocolMismatch,
                format!("unsupported protocol {}: this build speaks protocol {PROTOCOL}", self.protocol),
            ));
        }
        if self.operation != "synthesize" {
            return Err(Error::new_with_details(
                Code::UnsupportedOption,
                format!("operation {:?} is not supported by synthesize", self.operation),
                serde_json::json!({ "field": "operation", "value": self.operation }),
            ));
        }
        if self.text.trim().is_empty() {
            return Err(Error::new(Code::EmptyText, "text must be non-empty and not whitespace only"));
        }
        if self.text.contains('\0') {
            return Err(Error::new_with_details(
                Code::InvalidArgument,
                "text must not contain NUL characters",
                serde_json::json!({ "field": "text" }),
            ));
        }
        if self.rate != 1.0 {
            return Err(Error::new_with_details(
                Code::UnsupportedOption,
                format!("rate {} is not supported in protocol v1; only 1.0 is available", self.rate),
                serde_json::json!({ "field": "rate", "value": self.rate }),
            ));
        }
        let model = self.model.clone().unwrap_or_else(|| DEFAULT_MODEL.to_string());
        validate_model_id(&model, true)?;
        let codec_model = self.codec_model.clone().unwrap_or_else(|| DEFAULT_CODEC_MODEL.to_string());
        validate_model_id(&codec_model, false)?;
        if let Some(provider) = &self.execution_provider {
            if provider != "cpu" {
                return Err(Error::new_with_details(
                    Code::UnsupportedOption,
                    format!("execution_provider {provider:?} is not available in this CPU-only build"),
                    serde_json::json!({ "field": "execution_provider", "value": provider }),
                ));
            }
        }
        if let Some(quantization) = &self.quantization {
            if quantization != "auto" {
                return Err(Error::new_with_details(
                    Code::UnsupportedOption,
                    format!("quantization {quantization:?} is not supported; only \"auto\" is available"),
                    serde_json::json!({ "field": "quantization", "value": quantization }),
                ));
            }
        }
        if let Some(threads) = self.threads {
            if threads < 0 || threads > 1024 {
                return Err(Error::new_with_details(
                    Code::InvalidArgument,
                    format!("threads must be 0 (automatic) or a small positive integer, got {threads}"),
                    serde_json::json!({ "field": "threads", "value": threads }),
                ));
            }
        }
        if let Some(frames) = self.max_new_frames {
            if frames <= 0 || frames > 3750 {
                return Err(Error::new_with_details(
                    Code::InvalidArgument,
                    format!("max_new_frames must be in 1..=3750, got {frames}"),
                    serde_json::json!({ "field": "max_new_frames", "value": frames }),
                ));
            }
        }
        if let Some(budget) = self.chunk_token_budget {
            if budget <= 0 || budget > 375 {
                return Err(Error::new_with_details(
                    Code::InvalidArgument,
                    format!("chunk_token_budget must be in 1..=375, got {budget}"),
                    serde_json::json!({ "field": "chunk_token_budget", "value": budget }),
                ));
            }
        }
        if let Some(language) = &self.language {
            if language != "auto" && !LANGUAGES.contains(&language.as_str()) {
                return Err(Error::new_with_details(
                    Code::LanguageNotSupported,
                    format!("language {language:?} is not in the verified allow-list"),
                    serde_json::json!({ "field": "language", "value": language }),
                ));
            }
        }
        if let Some(prompt_text) = &self.prompt_text {
            if !prompt_text.trim().is_empty() {
                return Err(Error::new_with_details(
                    Code::UnsupportedOption,
                    "prompt_text is reserved until upstream conditioning is verified; only empty values are accepted",
                    serde_json::json!({ "field": "prompt_text" }),
                ));
            }
        }
        let voice = self.voice.clone().unwrap_or_else(|| "default".to_string());
        if self.prompt_audio.is_some() && voice != "default" {
            return Err(Error::new_with_details(
                Code::InvalidArgument,
                "voice and prompt_audio are mutually exclusive; choose one voice source",
                serde_json::json!({ "field": "voice" }),
            ));
        }
        // Output validation.
        let needs_file = matches!(self.output.mode, OutputMode::File | OutputMode::Both);
        let needs_device = matches!(self.output.mode, OutputMode::Device | OutputMode::Both);
        if needs_file && self.output.file.is_none() {
            return Err(Error::new_with_details(
                Code::InvalidArgument,
                "output.file is required for file and both modes",
                serde_json::json!({ "field": "output.file" }),
            ));
        }
        if !needs_file && self.output.file.is_some() {
            return Err(Error::new_with_details(
                Code::InvalidArgument,
                "output.file is only valid for file and both modes",
                serde_json::json!({ "field": "output.file" }),
            ));
        }
        if needs_device && self.output.device.is_none() {
            return Err(Error::new_with_details(
                Code::InvalidArgument,
                "output.device is required for device and both modes",
                serde_json::json!({ "field": "output.device" }),
            ));
        }
        if self.output.mode == OutputMode::Device || self.output.mode == OutputMode::Both {
            return Err(Error::new_with_details(
                Code::UnsupportedOption,
                "audio playback is not available in this build; use output.mode \"file\"",
                serde_json::json!({ "field": "output.mode", "value": self.output.mode }),
            ));
        }
        if let Some(file) = &self.output.file {
            if file.contains('\0') {
                return Err(Error::new_with_details(
                    Code::InvalidArgument,
                    "output.file must not contain NUL characters",
                    serde_json::json!({ "field": "output.file" }),
                ));
            }
            if std::path::Path::new(file).is_dir() {
                return Err(Error::new_with_details(
                    Code::InvalidArgument,
                    "output.file points to an existing directory",
                    serde_json::json!({ "field": "output.file", "value": file }),
                ));
            }
            if std::path::Path::new(file).exists() && !self.output.overwrite {
                return Err(Error::new_with_details(
                    Code::InvalidArgument,
                    "output.file already exists and overwrite is false",
                    serde_json::json!({ "field": "output.file", "value": file }),
                ));
            }
        }
        Ok(ValidatedRequest {
            request_id: self.request_id.clone(),
            text: self.text.clone(),
            model,
            codec_model,
            language: self.language.clone(),
            voice,
            prompt_audio: self.prompt_audio.clone(),
            sample_mode: self.sample_mode.unwrap_or(SampleMode::Fixed),
            seed: self.seed.unwrap_or(1234),
            max_new_frames: self.max_new_frames.unwrap_or(375),
            chunk_token_budget: self.chunk_token_budget.unwrap_or(75),
            normalize_text: self.normalize_text,
            threads: self.threads.unwrap_or(0),
            output: self.output.clone(),
        })
    }
}

fn validate_model_id(model: &str, tts: bool) -> crate::error::Result<()> {
    use crate::error::{Code, Error};
    if let Some(path) = model.strip_prefix("hf://") {
        if path != DEFAULT_TTS_REPO && path != DEFAULT_CODEC_REPO {
            return Err(Error::new_with_details(
                Code::UnsupportedFormat,
                format!(
                    "model {model:?} is not one of the pinned MOSS ONNX repositories; this build expects {DEFAULT_TTS_REPO} or {DEFAULT_CODEC_REPO}"
                ),
                serde_json::json!({ "field": if tts { "model" } else { "codec_model" }, "value": model }),
            ));
        }
        return Ok(());
    }
    // Local path: must be an existing directory.
    if std::fs::metadata(model).map(|m| m.is_dir()).unwrap_or(false) {
        return Ok(());
    }
    Err(Error::new_with_details(
        Code::ModelNotFound,
        format!("model path {model:?} does not exist or is not a directory"),
        serde_json::json!({ "field": if tts { "model" } else { "codec_model" }, "value": model }),
    ))
}

#[derive(Debug, Clone)]
pub struct ValidatedRequest {
    pub request_id: Option<String>,
    pub text: String,
    pub model: String,
    pub codec_model: String,
    pub language: Option<String>,
    pub voice: String,
    pub prompt_audio: Option<String>,
    pub sample_mode: SampleMode,
    pub seed: i64,
    pub max_new_frames: i64,
    pub chunk_token_budget: i64,
    pub normalize_text: bool,
    pub threads: i64,
    pub output: OutputOptions,
}
