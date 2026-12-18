//! Model download and cache management.
//!
//! Logical model pairs are pinned to immutable Hugging Face revisions; every
//! file is verified against its pinned SHA-256 (the LFS OID) after download.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::error::{Code, Error};

#[derive(Debug, Serialize)]
pub struct FileRecord {
    pub path: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Debug, Serialize)]
pub struct ModelRecord {
    pub role: &'static str,
    pub repository: &'static str,
    pub revision: &'static str,
    pub files: &'static [FileRecord],
    pub total_bytes: u64,
}

const fn files<const N: usize>(records: [FileRecord; N]) -> [FileRecord; N] {
    records
}

pub static TTS_MODEL: ModelRecord = ModelRecord {
    role: "tts",
    repository: "OpenMOSS-Team/MOSS-TTS-Nano-100M-ONNX",
    revision: "1a901c370ea95b087bb36ed0b6e227c51c9801ef",
    files: &files([
        FileRecord { path: "browser_poc_manifest.json", size: 503_354, sha256: "097d80e993dc29f0bae427590b4f77084a161cb578b50d82c29f455d5faa9eee" },
        FileRecord { path: "tts_browser_onnx_meta.json", size: 4_487, sha256: "3edf25232dcd0af3d061c837e9a968a39e2f8592e06777d740503c4f2244f95c" },
        FileRecord { path: "tokenizer.model", size: 470_897, sha256: "c353ee1479b536bf414c1b247f5542b6607fb8ae91320e5af1781fee200fddff" },
        FileRecord { path: "moss_tts_prefill.onnx", size: 283_305, sha256: "d56126dcd0574c2f15d98fc6b35eda68d0386b5bd9c5e38e28548d6f2ea8f3db" },
        FileRecord { path: "moss_tts_global_shared.data", size: 440_813_568, sha256: "bce8312c3df6a44545302cae229b61054fe0672e0b252ba59cba47adeed831dc" },
        FileRecord { path: "moss_tts_decode_step.onnx", size: 291_483, sha256: "698cbc2fc1c2feca16e5895614ed52bbb32ded10f236c076f477b2e69abf32d8" },
        FileRecord { path: "moss_tts_local_decoder.onnx", size: 49_231, sha256: "51aa754301b38550a5f9adda0ad93bd3dc95819afb511e6dcabf4a90b345a454" },
        FileRecord { path: "moss_tts_local_cached_step.onnx", size: 53_685, sha256: "aa9035fefc1c138a951a8bcfc0374fb03a25f1ece67f7f7f53bce349b84a1dd5" },
        FileRecord { path: "moss_tts_local_fixed_sampled_frame.onnx", size: 471_262, sha256: "40cdb00efc171c450cf91468e01429caa41b0252222cd308e978f58fe354afa8" },
        FileRecord { path: "moss_tts_local_shared.data", size: 229_678_080, sha256: "bae7782032c0fb12490ab42afe009f87ae6c75a0f0596fc7b5c08e4d5ee93916" },
    ]),
    total_bytes: 672_627_411,
};

pub static CODEC_MODEL: ModelRecord = ModelRecord {
    role: "codec",
    repository: "OpenMOSS-Team/MOSS-Audio-Tokenizer-Nano-ONNX",
    revision: "ceff0d0749bfb3fa2d61149794ec6feef0d1e1ae",
    files: &files([
        FileRecord { path: "codec_browser_onnx_meta.json", size: 17_036, sha256: "3e291c883bb7d11ff2fe8e964e3e495519760358859f35c951254c7741592731" },
        FileRecord { path: "moss_audio_tokenizer_encode.onnx", size: 815_775, sha256: "eadea4a645abdcf98714c7aead122ee2ce7da6e080f9f80b977cd1ca8e19473a" },
        FileRecord { path: "moss_audio_tokenizer_encode.data", size: 44_507_136, sha256: "aa751265b2bab2887eac224484546b194875aa7494b607115439b3dc6b228a2c" },
        FileRecord { path: "moss_audio_tokenizer_decode_full.onnx", size: 681_902, sha256: "0fbbafe3fd4afa2a019af5c5ced204af6e2d1db044fa40f021525d2aee95b4ac" },
        FileRecord { path: "moss_audio_tokenizer_decode_shared.data", size: 44_198_912, sha256: "e69d52e0f4e84ca27850557ee54face46632d3a5a16c89bd246c7c408466dcad" },
        FileRecord { path: "moss_audio_tokenizer_decode_step.onnx", size: 351_400, sha256: "9527c86a29e1837edec1f74db57d5eeaadb3a715af3382703566460afed25855" },
    ]),
    total_bytes: 90_578_835,
};

pub static MODEL_CATALOG: [(&str, &ModelRecord); 2] =
    [("moss-tts-nano-100m", &TTS_MODEL), ("moss-audio-tokenizer-nano", &CODEC_MODEL)];

pub fn resolve_model(identifier: Option<&str>) -> Result<&'static ModelRecord, Error> {
    match identifier {
        None | Some("default") => Ok(&TTS_MODEL),
        Some(id) => Ok(MODEL_CATALOG
            .iter()
            .find(|(name, _)| *name == id || *name == id.strip_prefix("hf://").unwrap_or(id))
            .map(|(_, record)| record)
            .ok_or_else(|| {
                Error::new(Code::InvalidArguments, "unknown model identifier")
                    .with_details(serde_json::json!({
                        "model": id,
                        "known": MODEL_CATALOG.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
                    }))
            })?),
    }
}

/// Resolve the model cache folder: `--cache-folder` wins, then
/// `$MOSS_TTS_CACHE`, then the platform cache directory.
pub fn cache_folder(override_path: Option<PathBuf>) -> Result<PathBuf, Error> {
    if let Some(path) = override_path {
        return Ok(path);
    }
    if let Ok(value) = std::env::var("MOSS_TTS_CACHE") {
        if !value.trim().is_empty() {
            return Ok(PathBuf::from(value));
        }
    }
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| Error::new(Code::Io, "cannot determine a cache folder: set MOSS_TTS_CACHE"))?;
    #[cfg(target_os = "macos")]
    let base = home.join("Library").join("Caches");
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("AppData").join("Local"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".cache"));
    Ok(base.join("moss-tts").join("models"))
}

#[derive(Debug)]
pub struct CacheState {
    pub complete: bool,
    pub missing: Vec<String>,
    pub corrupt: Vec<String>,
}

/// Cheap presence/size check (no hashing). Corrupt detection by hash happens
/// during download verification and explicit `doctor --verify`.
pub fn cache_state(folder: &Path, record: &ModelRecord) -> CacheState {
    let mut missing = Vec::new();
    let mut corrupt = Vec::new();
    for file in record.files {
        let path = model_dir(folder, record).join(file.path);
        match std::fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() && metadata.len() == file.size => {}
            Ok(_) => corrupt.push(file.path.to_string()),
            Err(_) => missing.push(file.path.to_string()),
        }
    }
    CacheState { complete: missing.is_empty() && corrupt.is_empty(), missing, corrupt }
}

/// Join an `owner/repo` repository identifier as separate path components so
/// Windows paths use native separators consistently (POSIX is unchanged).
pub fn repo_dir(folder: &Path, repository: &str) -> PathBuf {
    let mut path = folder.to_path_buf();
    for component in repository.split('/') {
        path.push(component);
    }
    path
}

fn model_dir(folder: &Path, record: &ModelRecord) -> PathBuf {
    repo_dir(folder, record.repository)
}

fn sha256_file(path: &Path) -> Result<String, Error> {
    let mut file = std::fs::File::open(path)
        .map_err(|source| Error::new(Code::Io, "failed to open file for hashing")
            .with_details(serde_json::json!({ "file": path.display().to_string(), "source": source.to_string() })))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 1024 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|source| Error::new(Code::Io, "failed to read file while hashing")
                .with_details(serde_json::json!({ "file": path.display().to_string(), "source": source.to_string() })))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(30)))
        .user_agent(concat!("moss-tts/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

#[derive(Debug, Serialize)]
pub struct DownloadedFile {
    pub path: String,
    pub size: u64,
    pub sha256: &'static str,
    pub downloaded: bool,
}

#[derive(Debug, Serialize)]
pub struct DownloadedModel {
    pub id: &'static str,
    pub repository: &'static str,
    pub revision: &'static str,
    pub files: Vec<DownloadedFile>,
}

#[derive(Debug, Serialize)]
pub struct DownloadSummary {
    pub tts: DownloadedModel,
    pub codec: DownloadedModel,
}

pub fn download_pair(
    folder: &Path,
    model: Option<&str>,
    codec_model: Option<&str>,
) -> Result<DownloadSummary, Error> {
    let tts_record = resolve_model(model)?;
    let codec_record = match codec_model {
        None | Some("default") => &CODEC_MODEL,
        Some(id) => resolve_model(Some(id))?,
    };
    let agent = http_agent();
    let tts = download_model(&agent, folder, tts_record)?;
    let codec = download_model(&agent, folder, codec_record)?;
    Ok(DownloadSummary { tts, codec })
}

pub fn download_model(
    agent: &ureq::Agent,
    folder: &Path,
    record: &'static ModelRecord,
) -> Result<DownloadedModel, Error> {
    let identifier = MODEL_CATALOG
        .iter()
        .find(|(_, candidate)| std::ptr::eq(*candidate, record))
        .map(|(name, _)| *name)
        .unwrap_or("default");
    let directory = model_dir(folder, record);
    std::fs::create_dir_all(&directory)
        .map_err(|source| Error::new(Code::Io, "failed to create model cache directory")
            .with_details(serde_json::json!({ "folder": directory.display().to_string(), "source": source.to_string() })))?;
    let mut files = Vec::new();
    for file in record.files {
        let destination = directory.join(file.path);
        let mut downloaded = false;
        if let Ok(metadata) = std::fs::metadata(&destination) {
            if metadata.is_file() && metadata.len() == file.size {
                let hash = sha256_file(&destination)?;
                if hash == file.sha256 {
                    eprintln!("ok        {}/{}", record.repository, file.path);
                    files.push(DownloadedFile {
                        path: file.path.to_string(),
                        size: file.size,
                        sha256: file.sha256,
                        downloaded: false,
                    });
                    continue;
                }
                eprintln!("corrupt   {}/{}: re-downloading", record.repository, file.path);
            } else {
                eprintln!("incomplete {}/{}: re-downloading", record.repository, file.path);
            }
        } else {
            downloaded = true;
        }
        fetch_file(agent, record, file, &destination)?;
        let hash = sha256_file(&destination)?;
        if hash != file.sha256 {
            let _ = std::fs::remove_file(&destination);
            return Err(Error::new(Code::ChecksumMismatch, "downloaded model file failed SHA-256 verification")
                .with_details(serde_json::json!({
                    "file": file.path,
                    "expected_sha256": file.sha256,
                    "actual_sha256": hash,
                })));
        }
        eprintln!("downloaded {}/{}", record.repository, file.path);
        files.push(DownloadedFile {
            path: file.path.to_string(),
            size: file.size,
            sha256: file.sha256,
            downloaded,
        });
    }
    Ok(DownloadedModel {
        id: identifier,
        repository: record.repository,
        revision: record.revision,
        files,
    })
}

fn fetch_file(
    agent: &ureq::Agent,
    record: &ModelRecord,
    file: &FileRecord,
    destination: &Path,
) -> Result<(), Error> {
    let url = format!(
        "https://huggingface.co/{}/resolve/{}/{}",
        record.repository, record.revision, file.path
    );
    eprintln!("fetching  {url}");
    let mut response = agent
        .get(&url)
        .call()
        .map_err(|source| Error::new(Code::NetworkError, "model download request failed")
            .with_details(serde_json::json!({ "url": url, "source": source.to_string() })))?;
    let status = response.status();
    if status != 200 {
        return Err(Error::new(Code::NetworkError, "model download returned an unexpected HTTP status")
            .with_details(serde_json::json!({ "url": url, "status": status.as_u16() })));
    }
    let partial = destination.with_extension("part");
    let mut output = std::fs::File::create(&partial)
        .map_err(|source| Error::new(Code::Io, "failed to create partial download file")
            .with_details(serde_json::json!({ "file": partial.display().to_string(), "source": source.to_string() })))?;
    let mut reader = response.body_mut().as_reader();
    let mut written: u64 = 0;
    let mut buffer = [0u8; 256 * 1024];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|source| Error::new(Code::NetworkError, "model download stream failed")
                .with_details(serde_json::json!({ "url": url, "source": source.to_string() })))?;
        if read == 0 {
            break;
        }
        output
            .write_all(&buffer[..read])
            .map_err(|source| Error::new(Code::Io, "failed to write partial download file")
                .with_details(serde_json::json!({ "file": partial.display().to_string(), "source": source.to_string() })))?;
        written += read as u64;
        if written / (100 * 1024 * 1024) != (written - read as u64) / (100 * 1024 * 1024) {
            eprintln!("progress  {}/{}: {written} bytes", record.repository, file.path);
        }
    }
    output
        .flush()
        .map_err(|source| Error::new(Code::Io, "failed to flush partial download file")
            .with_details(serde_json::json!({ "file": partial.display().to_string(), "source": source.to_string() })))?;
    if written != file.size {
        let _ = std::fs::remove_file(&partial);
        return Err(Error::new(Code::ChecksumMismatch, "downloaded file size mismatch")
            .with_details(serde_json::json!({
                "file": file.path,
                "expected_size": file.size,
                "actual_size": written,
            })));
    }
    std::fs::rename(&partial, destination)
        .map_err(|source| Error::new(Code::Io, "failed to finalize downloaded file")
            .with_details(serde_json::json!({ "file": destination.display().to_string(), "source": source.to_string() })))?;
    Ok(())
}
