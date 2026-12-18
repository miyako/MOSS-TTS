//! Stable, machine-readable error codes (DESIGN.md §13).

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    InvalidArgument,
    InvalidArguments,
    EmptyText,
    UnsupportedPlatform,
    UnsupportedArchitecture,
    MissingExecutable,
    LaunchFailed,
    ProtocolMismatch,
    ModelNotFound,
    ModelNotCached,
    ModelDownloadFailed,
    ModelLoadFailed,
    UnsupportedFormat,
    VoiceNotFound,
    VoiceProfileInvalid,
    PromptAudioNotFound,
    PromptAudioUnsupported,
    PromptAudioInvalid,
    LanguageNotSupported,
    NormalizationFailed,
    UnsupportedOption,
    OutputFileError,
    AudioDeviceNotFound,
    AudioDeviceError,
    AudioBackpressure,
    Cancelled,
    Timeout,
    ProcessTerminated,
    BackendError,
    InternalError,
    InvalidProtocol,
    Io,
    NetworkError,
    ChecksumMismatch,
}

impl Code {
    pub fn as_str(self) -> &'static str {
        match self {
            Code::InvalidArgument => "invalid_argument",
            Code::InvalidArguments => "invalid_arguments",
            Code::EmptyText => "empty_text",
            Code::UnsupportedPlatform => "unsupported_platform",
            Code::UnsupportedArchitecture => "unsupported_architecture",
            Code::MissingExecutable => "missing_executable",
            Code::LaunchFailed => "launch_failed",
            Code::ProtocolMismatch => "protocol_mismatch",
            Code::ModelNotFound => "model_not_found",
            Code::ModelNotCached => "model_not_cached",
            Code::ModelDownloadFailed => "model_download_failed",
            Code::ModelLoadFailed => "model_load_failed",
            Code::UnsupportedFormat => "unsupported_format",
            Code::VoiceNotFound => "voice_not_found",
            Code::VoiceProfileInvalid => "voice_profile_invalid",
            Code::PromptAudioNotFound => "prompt_audio_not_found",
            Code::PromptAudioUnsupported => "prompt_audio_unsupported",
            Code::PromptAudioInvalid => "prompt_audio_invalid",
            Code::LanguageNotSupported => "language_not_supported",
            Code::NormalizationFailed => "normalization_failed",
            Code::UnsupportedOption => "unsupported_option",
            Code::OutputFileError => "output_file_error",
            Code::AudioDeviceNotFound => "audio_device_not_found",
            Code::AudioDeviceError => "audio_device_error",
            Code::AudioBackpressure => "audio_backpressure",
            Code::Cancelled => "cancelled",
            Code::Timeout => "timeout",
            Code::ProcessTerminated => "process_terminated",
            Code::BackendError => "backend_error",
            Code::InternalError => "internal_error",
            Code::InvalidProtocol => "invalid_protocol",
            Code::Io => "io",
            Code::NetworkError => "network_error",
            Code::ChecksumMismatch => "checksum_mismatch",
        }
    }

    /// Exit status for this class of error: 2 for caller errors, 1 for runtime failures.
    pub fn exit_status(self) -> i32 {
        match self {
            Code::InvalidArgument
            | Code::InvalidArguments
            | Code::EmptyText
            | Code::UnsupportedOption
            | Code::LanguageNotSupported
            | Code::VoiceNotFound
            | Code::VoiceProfileInvalid
            | Code::PromptAudioNotFound
            | Code::PromptAudioUnsupported
            | Code::PromptAudioInvalid
            | Code::ModelNotFound
            | Code::ModelNotCached
            | Code::UnsupportedFormat
            | Code::InvalidProtocol
            | Code::OutputFileError
            | Code::AudioDeviceNotFound => 2,
            _ => 1,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Error {
    pub code: Code,
    pub message: String,
    pub details: Option<serde_json::Value>,
}

impl Error {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Error { code, message: message.into(), details: None }
    }

    pub fn new_with_details(
        code: Code,
        message: impl Into<String>,
        details: serde_json::Value,
    ) -> Self {
        Error { code, message: message.into(), details: Some(details) }
    }

    /// Builder form: attach structured details to an existing error.
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    /// Exit status for this error instance.
    pub fn exit_code(&self) -> u8 {
        self.code.exit_status() as u8
    }

    pub fn to_json(&self) -> serde_json::Value {
        let mut error = serde_json::json!({ "code": self.code.as_str(), "message": self.message });
        if let Some(details) = &self.details {
            error["details"] = details.clone();
        }
        serde_json::json!({ "protocol": 1, "error": error })
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code.as_str(), self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Emit one JSON error line on stderr and exit with the documented status.
pub fn fail(error: &Error) -> ! {
    eprintln!("{}", error.to_json());
    std::process::exit(error.code.exit_status());
}
