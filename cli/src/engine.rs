//! ONNX inference engine: exact port of upstream `ort_cpu_runtime.py`
//! (generation loop) and `onnx_tts_runtime.py` (codec decode / prompt encode).
//!
//! Randomness comes from the numpy-compatible `rng` module so that `fixed`
//! sampling reproduces the Python oracle bit-for-bit given the same seed.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::{Code, Error};
use crate::models;
use crate::rng::Pcg64;

// ---------------------------------------------------------------------------
// Manifests
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct TtsMeta {
    pub files: TtsFiles,
    #[serde(rename = "model_config")]
    pub model_config: ModelConfig,
    pub onnx: OnnxNames,
}

#[derive(Debug, Deserialize)]
pub struct TtsFiles {
    pub prefill: String,
    pub decode_step: String,
    pub local_decoder: String,
    #[serde(default)]
    pub local_cached_step: Option<String>,
    #[serde(default)]
    pub local_fixed_sampled_frame: Option<String>,
    #[serde(default)]
    pub local_greedy_frame: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ModelConfig {
    pub n_vq: i64,
    #[serde(default)]
    pub row_width: i64,
    pub hidden_size: i64,
    pub global_layers: i64,
    pub global_heads: i64,
    pub head_dim: i64,
    pub local_layers: i64,
    pub local_heads: i64,
    pub local_head_dim: i64,
    #[serde(default)]
    pub audio_pad_token_id: i64,
    pub audio_start_token_id: i64,
    pub audio_end_token_id: i64,
    pub audio_user_slot_token_id: i64,
    pub audio_assistant_slot_token_id: i64,
}

#[derive(Debug, Deserialize)]
pub struct OnnxNames {
    #[serde(rename = "prefill_output_names")]
    pub prefill_output_names: Vec<String>,
    #[serde(rename = "decode_input_names")]
    pub decode_input_names: Vec<String>,
    #[serde(rename = "decode_output_names")]
    pub decode_output_names: Vec<String>,
    #[serde(rename = "local_cached_input_names", default)]
    pub local_cached_input_names: Vec<String>,
    #[serde(rename = "local_cached_output_names", default)]
    pub local_cached_output_names: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct CodecMeta {
    pub files: CodecFiles,
    pub codec_config: CodecConfig,
}

#[derive(Debug, Deserialize)]
pub struct CodecFiles {
    pub encode: String,
    #[serde(rename = "decode_full")]
    pub decode_full: String,
}

#[derive(Debug, Deserialize)]
pub struct CodecConfig {
    pub sample_rate: i64,
    pub channels: i64,
    pub num_quantizers: i64,
}

#[derive(Debug, Deserialize)]
pub struct BuiltinVoice {
    pub voice: String,
    pub language: Option<String>,
    #[serde(default)]
    pub prompt_audio_codes: Vec<Vec<i64>>,
}

#[derive(Debug, Deserialize)]
pub struct Manifest {
    #[serde(rename = "generation_defaults")]
    pub generation_defaults: GenerationDefaults,
    pub tts_config: TtsConfig,
    pub prompt_templates: PromptTemplates,
    #[serde(rename = "builtin_voices", default)]
    pub builtin_voices: Vec<BuiltinVoice>,
}

#[derive(Debug, Deserialize)]
pub struct GenerationDefaults {
    pub max_new_frames: i64,
    pub do_sample: bool,
    #[serde(default = "default_one")]
    pub text_temperature: f64,
    #[serde(default = "default_one")]
    pub text_top_p: f64,
    #[serde(default = "default_fifty")]
    pub text_top_k: i64,
    #[serde(default = "default_temperature")]
    pub audio_temperature: f64,
    #[serde(default = "default_top_p")]
    pub audio_top_p: f64,
    #[serde(default = "default_top_k")]
    pub audio_top_k: i64,
    #[serde(default = "default_rep_penalty")]
    pub audio_repetition_penalty: f64,
    #[serde(default = "default_sample_mode")]
    pub sample_mode: String,
}

fn default_one() -> f64 {
    1.0
}
fn default_fifty() -> i64 {
    50
}
fn default_temperature() -> f64 {
    0.8
}
fn default_top_p() -> f64 {
    0.95
}
fn default_top_k() -> i64 {
    25
}
fn default_rep_penalty() -> f64 {
    1.2
}
fn default_sample_mode() -> String {
    "fixed".to_string()
}

#[derive(Debug, Deserialize)]
pub struct TtsConfig {
    pub n_vq: i64,
    pub audio_pad_token_id: i64,
    pub audio_start_token_id: i64,
    pub audio_end_token_id: i64,
    pub audio_user_slot_token_id: i64,
    pub audio_assistant_slot_token_id: i64,
    #[serde(default)]
    pub audio_codebook_sizes: Vec<i64>,
}

#[derive(Debug, Deserialize)]
pub struct PromptTemplates {
    pub user_prompt_prefix_token_ids: Vec<i64>,
    pub user_prompt_after_reference_token_ids: Vec<i64>,
    pub assistant_prompt_prefix_token_ids: Vec<i64>,
}

pub fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, Error> {
    let bytes = std::fs::read(path).map_err(|source| {
        Error::new(Code::ModelLoadFailed, "failed to read model metadata file").with_details(
            serde_json::json!({ "file": path.display().to_string(), "source": source.to_string() }),
        )
    })?;
    serde_json::from_slice(&bytes).map_err(|source| {
        Error::new(Code::ModelLoadFailed, "failed to parse model metadata file").with_details(
            serde_json::json!({ "file": path.display().to_string(), "source": source.to_string() }),
        )
    })
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

type PastTensor = (String, Vec<f32>, Vec<i64>);

pub struct Engine {
    _environment: ort::environment::Environment,
    prefill: ort::session::Session,
    decode: ort::session::Session,
    local_decoder: ort::session::Session,
    local_cached: Option<ort::session::Session>,
    local_fixed: Option<ort::session::Session>,
    codec_decode: ort::session::Session,
    codec_encode: Option<ort::session::Session>,
    pub tts_meta: TtsMeta,
    pub codec_meta: CodecMeta,
    pub manifest: Manifest,
}

fn session_from_path(
    environment: &ort::environment::Environment,
    path: &Path,
    threads: usize,
) -> Result<ort::session::Session, Error> {
    let mut builder = ort::session::Session::builder(environment).map_err(|source| {
        Error::new(Code::ModelLoadFailed, "failed to create session builder")
            .with_details(serde_json::json!({ "source": source.to_string() }))
    })?
        .with_optimization_level(ort::session::builder::GraphOptimizationLevel::Level3)
        .map_err(|source| Error::new(Code::ModelLoadFailed, "failed to set optimization level")
            .with_details(serde_json::json!({ "source": source.to_string() })))?
        .with_intra_threads(threads.max(1))
        .map_err(|source| Error::new(Code::ModelLoadFailed, "failed to set thread count")
            .with_details(serde_json::json!({ "source": source.to_string() })))?
        .with_inter_threads(1)
        .map_err(|source| Error::new(Code::ModelLoadFailed, "failed to set inter threads")
            .with_details(serde_json::json!({ "source": source.to_string() })))?;
    builder
        .commit_from_file(path)
        .map_err(|source| Error::new(Code::ModelLoadFailed, "failed to load ONNX graph")
            .with_details(serde_json::json!({
                "file": path.display().to_string(),
                "source": source.to_string(),
            })))
}

static ENVIRONMENT: std::sync::OnceLock<ort::environment::Environment> = std::sync::OnceLock::new();

fn init_ort(_threads: usize) -> Result<ort::environment::Environment, Error> {
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment.clone());
    }
    // Resolve the bundled runtime library next to the executable first, then
    // fall back to the default dynamic-link search (dev builds).
    let library_path = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(onnxruntime_name())))
        .filter(|path| path.exists());
    let builder = match library_path {
        Some(path) => ort::init_from(path),
        // Release builds bundle the runtime library beside the executable;
        // without it, ort::init() would panic inside dlopen. Dev builds keep
        // the default dynamic-link search (target/debug, system paths).
        #[cfg(debug_assertions)]
        None => Ok(ort::init()),
        #[cfg(not(debug_assertions))]
        None => {
            return Err(Error::new(
                Code::BackendError,
                "ONNX Runtime library not found beside the executable",
            )
            .with_details(serde_json::json!({
                "expected": onnxruntime_name(),
                "hint": "install the onnxruntime shared library in the same directory as this executable"
            })))
        }
    };
    let environment = match builder {
        Ok(b) => b.with_name("moss-tts").build(),
        Err(source) => {
            return Err(Error::new(Code::BackendError, "failed to load ONNX Runtime library")
                .with_details(serde_json::json!({ "source": source.to_string() })))
        }
    }
    .map_err(|source| {
        Error::new(Code::BackendError, "failed to initialize ONNX Runtime")
            .with_details(serde_json::json!({ "source": source.to_string() }))
    })?;
    let _ = ENVIRONMENT.set(environment.clone());
    Ok(environment)
}

fn onnxruntime_name() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "libonnxruntime.1.23.2.dylib"
    }
    #[cfg(target_os = "windows")]
    {
        "onnxruntime.dll"
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        "libonnxruntime.so.1"
    }
}

impl Engine {
    /// Load all sessions from a directory pair (TTS dir + codec dir).
    pub fn load(
        tts_dir: &Path,
        codec_dir: &Path,
        threads: usize,
    ) -> Result<Engine, Error> {
        let environment = init_ort(threads)?;
        let tts_meta: TtsMeta = read_json(&tts_dir.join("tts_browser_onnx_meta.json"))?;
        let codec_meta: CodecMeta = read_json(&codec_dir.join("codec_browser_onnx_meta.json"))?;
        let manifest: Manifest = read_json(&tts_dir.join("browser_poc_manifest.json"))?;
        let prefill = session_from_path(&environment, &tts_dir.join(&tts_meta.files.prefill), threads)?;
        let decode = session_from_path(&environment, &tts_dir.join(&tts_meta.files.decode_step), threads)?;
        let local_decoder = session_from_path(&environment, &tts_dir.join(&tts_meta.files.local_decoder), threads)?;
        let local_cached = tts_meta
            .files
            .local_cached_step
            .as_ref()
            .map(|file| session_from_path(&environment, &tts_dir.join(file), threads))
            .transpose()?;
        let local_fixed = tts_meta
            .files
            .local_fixed_sampled_frame
            .as_ref()
            .map(|file| session_from_path(&environment, &tts_dir.join(file), threads))
            .transpose()?;
        let codec_decode = session_from_path(&environment, &codec_dir.join(&codec_meta.files.decode_full), threads)?;
        let codec_encode = Some(session_from_path(&environment, &codec_dir.join(&codec_meta.files.encode), threads)?);
        Ok(Engine {
            _environment: environment,
            prefill,
            decode,
            local_decoder,
            local_cached,
            local_fixed,
            codec_decode,
            codec_encode,
            tts_meta,
            codec_meta,
            manifest,
        })
    }

    /// Load from the default model cache layout.
    pub fn load_from_cache(cache_folder: &Path, threads: usize) -> Result<Engine, Error> {
        let tts_dir = models::repo_dir(&cache_folder, models::TTS_MODEL.repository);
        let codec_dir = models::repo_dir(&cache_folder, models::CODEC_MODEL.repository);
        let state = models::cache_state(cache_folder, &models::TTS_MODEL);
        if !state.complete {
            return Err(Error::new(Code::ModelNotCached, "TTS model is not fully cached")
                .with_details(serde_json::json!({
                    "missing_files": state.missing,
                    "corrupt_files": state.corrupt,
                    "hint": "run: moss-tts download-model",
                })));
        }
        let codec_state = models::cache_state(cache_folder, &models::CODEC_MODEL);
        if !codec_state.complete {
            return Err(Error::new(Code::ModelNotCached, "codec model is not fully cached")
                .with_details(serde_json::json!({
                    "missing_files": codec_state.missing,
                    "corrupt_files": codec_state.corrupt,
                    "hint": "run: moss-tts download-model",
                })));
        }
        Engine::load(&tts_dir, &codec_dir, threads)
    }

    pub fn resolve_builtin_voice(&self, name: Option<&str>) -> Result<&BuiltinVoice, Error> {
        let default = self.manifest.builtin_voices.first().ok_or_else(|| {
            Error::new(Code::ModelLoadFailed, "manifest has no builtin voices")
        })?;
        let requested = name.filter(|value| !value.is_empty() && *value != "default");
        let resolved = match requested {
            None => default,
            Some(raw) => {
                let stripped = raw.strip_prefix("builtin:").unwrap_or(raw);
                self.manifest
                    .builtin_voices
                    .iter()
                    .find(|voice| voice.voice == stripped)
                    .ok_or_else(|| {
                        Error::new(Code::VoiceNotFound, "built-in voice not found").with_details(
                            serde_json::json!({
                                "voice": raw,
                                "known": self.manifest.builtin_voices.iter().map(|v| v.voice.clone()).collect::<Vec<_>>(),
                            }),
                        )
                    })?
            }
        };
        Ok(resolved)
    }
}

// ---------------------------------------------------------------------------
// Row assembly
// ---------------------------------------------------------------------------

pub struct RequestRows {
    pub input_ids: Vec<i64>,
    pub row_count: usize,
}

pub fn build_request_rows(
    manifest: &Manifest,
    prompt_audio_codes: &[Vec<i64>],
    text_token_ids: &[i64],
) -> RequestRows {
    let config = &manifest.tts_config;
    let row_width = config.n_vq as usize + 1;
    let templates = &manifest.prompt_templates;
    let mut prefix_ids: Vec<i64> = templates.user_prompt_prefix_token_ids.clone();
    prefix_ids.push(config.audio_start_token_id);
    let mut suffix_ids: Vec<i64> = vec![config.audio_end_token_id];
    suffix_ids.extend(templates.user_prompt_after_reference_token_ids.iter().copied());
    suffix_ids.extend(text_token_ids.iter().copied());
    suffix_ids.extend(templates.assistant_prompt_prefix_token_ids.iter().copied());
    suffix_ids.push(config.audio_start_token_id);

    let mut rows: Vec<Vec<i64>> = Vec::new();
    let mut push_text_row = |rows: &mut Vec<Vec<i64>>, token_id: i64| {
        let mut row = vec![config.audio_pad_token_id; row_width];
        row[0] = token_id;
        rows.push(row);
    };
    for token_id in &prefix_ids {
        push_text_row(&mut rows, *token_id);
    }
    for code_row in prompt_audio_codes {
        let mut row = vec![config.audio_pad_token_id; row_width];
        row[0] = config.audio_user_slot_token_id;
        for (index, code) in code_row.iter().take(config.n_vq as usize).enumerate() {
            row[index + 1] = *code;
        }
        rows.push(row);
    }
    for token_id in &suffix_ids {
        push_text_row(&mut rows, *token_id);
    }
    let row_total = rows.len();
    let input_ids: Vec<i64> = rows.into_iter().flatten().collect();
    RequestRows { input_ids, row_count: row_total }
}

// ---------------------------------------------------------------------------
// Sampling helpers (host-side `full` / `greedy` modes)
// ---------------------------------------------------------------------------

fn apply_repetition_penalty(values: &mut Vec<f32>, previous: &[i64], penalty: f64) {
    if previous.is_empty() || penalty == 1.0 {
        return;
    }
    let penalty = penalty as f32;
    let mut seen: Vec<i64> = previous.to_vec();
    seen.sort_unstable();
    seen.dedup();
    for token_id in seen {
        if token_id < 0 || token_id as usize >= values.len() {
            continue;
        }
        let value = &mut values[token_id as usize];
        *value = if *value < 0.0 { *value * penalty } else { *value / penalty };
    }
}

fn softmax(values: &[f32]) -> Vec<f64> {
    let max_value = values.iter().copied().fold(f32::NEG_INFINITY, f32::max) as f64;
    let shifted: Vec<f64> = values.iter().map(|&v| v as f64 - max_value).collect();
    let sum: f64 = shifted.iter().map(|v| v.exp()).sum();
    shifted.iter().map(|v| v.exp() / sum).collect()
}

/// Upstream `_sample_from_scores`.
fn sample_from_scores(
    values: &[f32],
    do_sample: bool,
    temperature: f64,
    top_k: i64,
    top_p: f64,
    rng: &mut Pcg64,
) -> usize {
    if !do_sample {
        return values
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(index, _)| index)
            .unwrap_or(0);
    }
    assert!(temperature > 0.0, "temperature must be positive when do_sample=true");
    let mut scores: Vec<f32> = values.iter().map(|&v| v / temperature as f32).collect();
    let length = scores.len() as i64;
    if top_k > 0 && top_k < length {
        let mut sorted_desc = scores.clone();
        sorted_desc.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
        let threshold = sorted_desc[(top_k - 1) as usize];
        for score in scores.iter_mut() {
            if *score < threshold {
                *score = f32::NEG_INFINITY;
            }
        }
    }
    if top_p > 0.0 && top_p < 1.0 {
        let mut indexed: Vec<(usize, f32)> =
            scores.iter().copied().enumerate().collect();
        indexed.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let sorted_scores: Vec<f32> = indexed.iter().map(|(_, v)| *v).collect();
        let sorted_probs = softmax(&sorted_scores);
        let mut remove_mask = vec![false; indexed.len()];
        let mut cumulative = 0.0f64;
        for (index, probability) in sorted_probs.iter().enumerate() {
            cumulative += probability;
            if cumulative > top_p {
                remove_mask[index] = true;
            }
        }
        for index in (1..remove_mask.len()).rev() {
            remove_mask[index] = remove_mask[index - 1];
        }
        if !remove_mask.is_empty() {
            remove_mask[0] = false;
        }
        for (index, should_remove) in remove_mask.iter().enumerate() {
            if *should_remove {
                let original = indexed[index].0;
                scores[original] = f32::NEG_INFINITY;
            }
        }
    }
    let probabilities = softmax(&scores);
    let mut random_value = rng.random();
    for (index, probability) in probabilities.iter().enumerate() {
        random_value -= probability;
        if random_value <= 0.0 {
            return index;
        }
    }
    scores
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(index, _)| index)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Session helpers
// ---------------------------------------------------------------------------

fn tensor_i64(data: Vec<i64>, dims: Vec<i64>) -> Result<ort::value::Tensor<i64>, Error> {
    ort::value::Tensor::from_array((dims, data)).map_err(|source| {
        Error::new(Code::BackendError, "failed to create i64 tensor")
            .with_details(serde_json::json!({ "source": source.to_string() }))
    })
}

fn tensor_i32(data: Vec<i32>, dims: Vec<i64>) -> Result<ort::value::Tensor<i32>, Error> {
    ort::value::Tensor::from_array((dims, data)).map_err(|source| {
        Error::new(Code::BackendError, "failed to create i32 tensor")
            .with_details(serde_json::json!({ "source": source.to_string() }))
    })
}

fn tensor_f32(data: Vec<f32>, dims: Vec<i64>) -> Result<ort::value::Tensor<f32>, Error> {
    ort::value::Tensor::from_array((dims, data)).map_err(|source| {
        Error::new(Code::BackendError, "failed to create f32 tensor")
            .with_details(serde_json::json!({ "source": source.to_string() }))
    })
}

fn output_tensor_i32(
    outputs: &ort::session::SessionOutputs<'_>,
    name: &str,
) -> Result<(Vec<i64>, Vec<i32>), Error> {
    let value = outputs.get(name).ok_or_else(|| {
        Error::new(Code::BackendError, "missing expected output tensor")
            .with_details(serde_json::json!({ "output": name }))
    })?;
    let (shape, data) = value.try_extract_tensor::<i32>().map_err(|source| {
        Error::new(Code::BackendError, "failed to extract i32 output")
            .with_details(serde_json::json!({ "output": name, "source": source.to_string() }))
    })?;
    Ok((shape.to_vec(), data.to_vec()))
}

fn output_tensor_f32(
    outputs: &ort::session::SessionOutputs<'_>,
    name: &str,
) -> Result<(Vec<i64>, Vec<f32>), Error> {
    let value = outputs.get(name).ok_or_else(|| {
        Error::new(Code::BackendError, "missing expected output tensor")
            .with_details(serde_json::json!({ "output": name }))
    })?;
    let (shape, data) = value.try_extract_tensor::<f32>().map_err(|source| {
        Error::new(Code::BackendError, "failed to extract f32 output")
            .with_details(serde_json::json!({ "output": name, "source": source.to_string() }))
    })?;
    Ok((shape.to_vec(), data.to_vec()))
}

// ---------------------------------------------------------------------------
// Generation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct GenerationSettings {
    pub sample_mode: String,
    pub max_new_frames: usize,
}

pub struct GeneratedAudio {
    pub channels: Vec<Vec<f32>>,
    pub audio_length: usize,
}

impl Engine {
    fn extract_last_hidden(shape: &[i64], data: &[f32]) -> Result<Vec<f32>, Error> {
        if shape.len() == 2 {
            return Ok(data.to_vec());
        }
        if shape.len() == 3 && shape[0] == 1 {
            let hidden = shape[2] as usize;
            let last = data.len().checked_sub(hidden).ok_or_else(|| {
                Error::new(Code::BackendError, "global_hidden tensor smaller than hidden size")
            })?;
            return Ok(data[last..].to_vec());
        }
        Err(Error::new(Code::BackendError, "unexpected global_hidden shape")
            .with_details(serde_json::json!({ "shape": shape })))
    }

    /// Prefill + autoregressive frame loop (upstream `generate_audio_frames`).
    pub fn generate_frames(
        &mut self,
        rows: &RequestRows,
        rng: &mut Pcg64,
        settings: &GenerationSettings,
    ) -> Result<Vec<Vec<i64>>, Error> {
        let config = &self.manifest.tts_config;
        let n_vq = config.n_vq as usize;
        let row_width = n_vq + 1;
        let meta = &self.tts_meta;

        // ---------------- prefill ----------------
        let attention = vec![1i32; rows.row_count];
        let prefill_inputs = ort::inputs![
            "input_ids" => tensor_i32(rows.input_ids.iter().map(|&v| v as i32).collect(), vec![1, rows.row_count as i64, row_width as i64])?,
            "attention_mask" => tensor_i32(attention, vec![1, rows.row_count as i64])?,
        ];
        let (hidden_shape, hidden_data, mut pasts): (Vec<i64>, Vec<f32>, Vec<PastTensor>) = {
            let outputs = self
                .prefill
                .run(prefill_inputs)
                .map_err(|source| Error::new(Code::BackendError, "prefill failed")
                    .with_details(serde_json::json!({ "source": source.to_string() })))?;
            let (hidden_shape, hidden_data) = output_tensor_f32(&outputs, "global_hidden")?;
            let mut pasts: Vec<PastTensor> = Vec::new();
            for name in meta.onnx.prefill_output_names.iter().skip(1) {
                let (shape, data) = output_tensor_f32(&outputs, name)?;
                pasts.push((name.replace("present_", "past_"), data, shape));
            }
            (hidden_shape, hidden_data, pasts)
        };
        let mut global_hidden = Engine::extract_last_hidden(&hidden_shape, &hidden_data)?;
        let mut past_valid_length: i64 = rows.row_count as i64;

        let do_sample = settings.sample_mode != "greedy";
        let defaults = &self.manifest.generation_defaults;
        let mut generated_frames: Vec<Vec<i64>> = Vec::new();
        let mut previous_tokens_by_channel: Vec<Vec<i64>> = vec![Vec::new(); n_vq];
        let mut previous_token_sets_by_channel: Vec<std::collections::HashSet<i64>> =
            vec![std::collections::HashSet::new(); n_vq];
        let codebook_size = config
            .audio_codebook_sizes
            .first()
            .copied()
            .unwrap_or(1024) as usize;

        for _step in 0..settings.max_new_frames {
            let mut frame: Vec<i64> = Vec::with_capacity(n_vq);
            if settings.sample_mode == "fixed" {
                let session = self.local_fixed.as_mut().ok_or_else(|| {
                    Error::new(Code::ModelLoadFailed, "model has no local_fixed_sampled_frame graph")
                })?;
                let mut mask = vec![0i32; n_vq * codebook_size];
                for (channel_index, tokens) in previous_token_sets_by_channel.iter().enumerate() {
                    for &token in tokens {
                        if token >= 0 && (token as usize) < codebook_size {
                            mask[channel_index * codebook_size + token as usize] = 1;
                        }
                    }
                }
                let assistant_u = rng.random().clamp(0.0, 0.999_999_94) as f32;
                let audio_u: Vec<f32> = (0..n_vq)
                    .map(|_| rng.random().clamp(0.0, 0.999_999_94) as f32)
                    .collect();
                let inputs = ort::inputs![
                    "global_hidden" => tensor_f32(global_hidden.clone(), vec![1, global_hidden.len() as i64])?,
                    "repetition_seen_mask" => tensor_i32(mask, vec![1, n_vq as i64, codebook_size as i64])?,
                    "assistant_random_u" => tensor_f32(vec![assistant_u], vec![1])?,
                    "audio_random_u" => tensor_f32(audio_u, vec![1, n_vq as i64])?,
                ];
                let (should_continue, frame_tokens) = {
                    let outputs = session
                        .run(inputs)
                        .map_err(|source| Error::new(Code::BackendError, "local_fixed_sampled_frame failed")
                            .with_details(serde_json::json!({ "source": source.to_string() })))?;
                    let (_, should_continue) = output_tensor_i32(&outputs, "should_continue")?;
                    let (_, frame_tokens) = output_tensor_i32(&outputs, "frame_token_ids")?;
                    (should_continue, frame_tokens)
                };
                if should_continue.first().copied().unwrap_or(0) == 0 {
                    break;
                }
                frame = frame_tokens.iter().map(|&v| v as i64).collect();
                for (channel_index, &token) in frame.iter().enumerate().take(n_vq) {
                    previous_tokens_by_channel[channel_index].push(token);
                    previous_token_sets_by_channel[channel_index].insert(token);
                }
            } else {
                // full / greedy: host sampling through local_cached_step.
                let session = self.local_cached.as_mut().ok_or_else(|| {
                    Error::new(Code::ModelLoadFailed, "model has no local_cached_step graph")
                })?;
                let mut local_past: Vec<PastTensor> = meta
                    .model_config
                    .local_layers
                    .iterations()
                    .map(|layer| {
                        (
                            format!("local_past_key_{layer}"),
                            Vec::new(),
                            vec![1, 0, meta.model_config.local_heads, meta.model_config.local_head_dim],
                        )
                    })
                    .collect();
                local_past.extend(meta.model_config.local_layers.iterations().map(|layer| {
                    (
                        format!("local_past_value_{layer}"),
                        Vec::new(),
                        vec![1, 0, meta.model_config.local_heads, meta.model_config.local_head_dim],
                    )
                }));
                let mut local_valid: i64 = 0;
                let (text_logits, _, next_past) = Engine::run_local_cached_step(&self.tts_meta.onnx.local_cached_output_names, 
                    session,
                    &global_hidden,
                    0,
                    0,
                    0,
                    0,
                    local_valid,
                    local_past,
                )?;
                local_past = next_past;
                local_valid += 1;
                // Candidate scores for assistant-slot vs audio-end.
                let candidates = [
                    config.audio_assistant_slot_token_id,
                    config.audio_end_token_id,
                ];
                let candidate_scores: Vec<f32> = candidates
                    .iter()
                    .map(|&id| text_logits[id as usize])
                    .collect();
                let sampled_index = sample_from_scores(
                    &candidate_scores,
                    do_sample,
                    defaults.text_temperature,
                    defaults.text_top_k,
                    defaults.text_top_p,
                    rng,
                );
                let next_text_token = candidates[sampled_index];
                if next_text_token != config.audio_assistant_slot_token_id {
                    break;
                }
                let (_, audio_logits, next_past) = Engine::run_local_cached_step(&self.tts_meta.onnx.local_cached_output_names, 
                    session,
                    &global_hidden,
                    next_text_token,
                    0,
                    0,
                    1,
                    local_valid,
                    local_past,
                )?;
                local_past = next_past;
                local_valid += 1;
                let per_channel = audio_logits.len() / n_vq.max(1);
                let mut penalized: Vec<f32> =
                    audio_logits[..per_channel].to_vec();
                apply_repetition_penalty(
                    &mut penalized,
                    &previous_tokens_by_channel[0],
                    defaults.audio_repetition_penalty,
                );
                let token = sample_from_scores(
                    &penalized,
                    do_sample,
                    defaults.audio_temperature,
                    defaults.audio_top_k,
                    defaults.audio_top_p,
                    rng,
                ) as i64;
                frame.push(token);
                previous_tokens_by_channel[0].push(token);
                previous_token_sets_by_channel[0].insert(token);
                let mut previous_token = token;
                for channel_index in 1..n_vq {
                    let (_, audio_logits, next_past) = Engine::run_local_cached_step(&self.tts_meta.onnx.local_cached_output_names, 
                        session,
                        &global_hidden,
                        0,
                        previous_token,
                        (channel_index - 1) as i64,
                        2,
                        local_valid,
                        local_past,
                    )?;
                    local_past = next_past;
                    local_valid += 1;
                    let start = channel_index * per_channel;
                    let mut penalized: Vec<f32> =
                        audio_logits[start..start + per_channel].to_vec();
                    apply_repetition_penalty(
                        &mut penalized,
                        &previous_tokens_by_channel[channel_index],
                        defaults.audio_repetition_penalty,
                    );
                    let token = sample_from_scores(
                        &penalized,
                        do_sample,
                        defaults.audio_temperature,
                        defaults.audio_top_k,
                        defaults.audio_top_p,
                        rng,
                    ) as i64;
                    frame.push(token);
                    previous_tokens_by_channel[channel_index].push(token);
                    previous_token_sets_by_channel[channel_index].insert(token);
                    previous_token = token;
                }
            }

            generated_frames.push(frame.clone());

            // ---------------- decode step ----------------
            let mut next_row = vec![config.audio_pad_token_id; row_width];
            next_row[0] = config.audio_assistant_slot_token_id;
            for (index, &token) in frame.iter().enumerate().take(n_vq) {
                next_row[index + 1] = token;
            }
            let mut inputs: Vec<(String, ort::value::DynValue)> = vec![
                ("input_ids".to_string(), tensor_i32(next_row.iter().map(|&v| v as i32).collect(), vec![1, 1, row_width as i64])?.into()),
                ("past_valid_lengths".to_string(), tensor_i32(vec![past_valid_length as i32], vec![1])?.into()),
            ];
            for (name, data, shape) in &pasts {
                inputs.push((name.clone(), tensor_f32(data.clone(), shape.to_vec())?.into()));
            }
            let (hidden_shape, hidden_data, new_pasts) = {
                let outputs = self
                    .decode
                    .run(inputs)
                    .map_err(|source| Error::new(Code::BackendError, "decode step failed")
                        .with_details(serde_json::json!({ "source": source.to_string() })))?;
                let (hidden_shape, hidden_data) = output_tensor_f32(&outputs, "global_hidden")?;
                let mut new_pasts: Vec<PastTensor> = Vec::with_capacity(pasts.len());
                for name in meta.onnx.decode_output_names.iter().skip(1) {
                    let (shape, data) = output_tensor_f32(&outputs, name)?;
                    new_pasts.push((name.replace("present_", "past_"), data, shape));
                }
                (hidden_shape, hidden_data, new_pasts)
            };
            global_hidden = Engine::extract_last_hidden(&hidden_shape, &hidden_data)?;
            past_valid_length += 1;
            pasts = new_pasts;
        }
        Ok(generated_frames)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_local_cached_step(
        output_names: &[String],
        session: &mut ort::session::Session,
        global_hidden: &[f32],
        text_token_id: i64,
        audio_token_id: i64,
        channel_index: i64,
        step_type: i64,
        past_valid_length: i64,
        local_past: Vec<PastTensor>,
    ) -> Result<(Vec<f32>, Vec<f32>, Vec<PastTensor>), Error> {
        let mut inputs: Vec<(String, ort::value::DynValue)> = vec![
            ("global_hidden".to_string(), tensor_f32(global_hidden.to_vec(), vec![1, global_hidden.len() as i64])?.into()),
            ("text_token_id".to_string(), tensor_i32(vec![text_token_id as i32], vec![1])?.into()),
            ("audio_token_id".to_string(), tensor_i32(vec![audio_token_id as i32], vec![1])?.into()),
            ("channel_index".to_string(), tensor_i32(vec![channel_index as i32], vec![1])?.into()),
            ("step_type".to_string(), tensor_i32(vec![step_type as i32], vec![1])?.into()),
            ("past_valid_lengths".to_string(), tensor_i32(vec![past_valid_length as i32], vec![1])?.into()),
        ];
        for (name, data, shape) in &local_past {
            inputs.push((name.clone(), tensor_f32(data.clone(), shape.to_vec())?.into()));
        }
        let (text_logits, audio_logits, next_past) = {
            let outputs = session
                .run(inputs)
                .map_err(|source| Error::new(Code::BackendError, "local_cached_step failed")
                    .with_details(serde_json::json!({ "source": source.to_string() })))?;
            let (_, text_logits) = output_tensor_f32(&outputs, "text_logits")?;
            let (_, audio_logits) = output_tensor_f32(&outputs, "audio_logits")?;
            let mut next_past: Vec<PastTensor> = Vec::new();
            for name in output_names.iter().skip(2) {
                let (shape, data) = output_tensor_f32(&outputs, name)?;
                next_past.push((name.replace("local_present_", "local_past_"), data, shape));
            }
            (text_logits, audio_logits, next_past)
        };
        Ok((text_logits, audio_logits, next_past))
    }

    /// Codec `decode_full`: frames → stereo samples (upstream `decode_full_audio`).
    pub fn decode_full(&mut self, frames: &[Vec<i64>]) -> Result<GeneratedAudio, Error> {
        let channels = self.codec_meta.codec_config.channels as usize;
        let num_quantizers = self.codec_meta.codec_config.num_quantizers as usize;
        if frames.is_empty() {
            return Ok(GeneratedAudio { channels: vec![Vec::new(); channels], audio_length: 0 });
        }
        let frame_count = frames.len();
        let mut codes = vec![0i32; frame_count * num_quantizers];
        for (frame_index, frame) in frames.iter().enumerate() {
            for (quantizer, &code) in frame.iter().take(num_quantizers).enumerate() {
                codes[frame_index * num_quantizers + quantizer] = code as i32;
            }
        }
        let inputs = ort::inputs![
            "audio_codes" => tensor_i32(codes, vec![1, frame_count as i64, num_quantizers as i64])?,
            "audio_code_lengths" => tensor_i32(vec![frame_count as i32], vec![1])?,
        ];
        let (audio_shape, audio_data, lengths) = {
            let outputs = self
                .codec_decode
                .run(inputs)
                .map_err(|source| Error::new(Code::BackendError, "codec decode failed")
                    .with_details(serde_json::json!({ "source": source.to_string() })))?;
            let (audio_shape, audio_data) = output_tensor_f32(&outputs, "audio")?;
            let (_, lengths) = output_tensor_i32(&outputs, "audio_lengths")?;
            (audio_shape, audio_data, lengths)
        };
        let audio_length = lengths.first().copied().unwrap_or(0).max(0) as usize;
        // audio shape [1, channels, S] channel-major.
        let total_samples = audio_shape.get(2).copied().unwrap_or(0) as usize;
        let mut result: Vec<Vec<f32>> = Vec::with_capacity(channels);
        for channel_index in 0..channels {
            let start = channel_index * total_samples;
            result.push(audio_data[start..start + audio_length].to_vec());
        }
        Ok(GeneratedAudio { channels: result, audio_length })
    }

    /// Codec `encode`: stereo waveform [1,2,T] → prompt code rows.
    pub fn encode_reference(
        &mut self,
        waveform: &[f32],
        sample_count: usize,
    ) -> Result<Vec<Vec<i64>>, Error> {
        let session = self.codec_encode.as_mut().ok_or_else(|| {
            Error::new(Code::ModelLoadFailed, "model has no codec encode graph")
        })?;
        let num_quantizers = self.codec_meta.codec_config.num_quantizers as usize;
        let inputs = ort::inputs![
            "waveform" => tensor_f32(waveform.to_vec(), vec![1, 2, sample_count as i64])?,
            "input_lengths" => tensor_i32(vec![sample_count as i32], vec![1])?,
        ];
        let (codes_shape, codes, lengths) = {
            let outputs = session
                .run(inputs)
                .map_err(|source| Error::new(Code::BackendError, "codec encode failed")
                    .with_details(serde_json::json!({ "source": source.to_string() })))?;
            let (codes_shape, codes) = output_tensor_i32(&outputs, "audio_codes")?;
            let (_, lengths) = output_tensor_i32(&outputs, "audio_code_lengths")?;
            (codes_shape, codes, lengths)
        };
        let code_length = lengths.first().copied().unwrap_or(0).max(0) as usize;
        let frames_dim = codes_shape.get(1).copied().unwrap_or(0) as usize;
        let mut rows: Vec<Vec<i64>> = Vec::with_capacity(code_length);
        for frame_index in 0..code_length.min(frames_dim) {
            let mut row = Vec::with_capacity(num_quantizers);
            for quantizer in 0..num_quantizers {
                let index = frame_index * num_quantizers + quantizer;
                row.push(codes.get(index).copied().unwrap_or(0) as i64);
            }
            rows.push(row);
        }
        Ok(rows)
    }
}

trait Iterations {
    fn iterations(&self) -> std::ops::Range<i64>;
}

impl Iterations for i64 {
    fn iterations(&self) -> std::ops::Range<i64> {
        0..*self
    }
}
