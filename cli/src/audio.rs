//! WAV output (PCM16) and reference-audio reading.

use std::path::Path;

use crate::error::{Code, Error};

/// Write interleaved stereo/mono float samples as PCM16 WAV.
/// Samples are clipped to [-1, 1], scaled by 32767 and rounded (upstream
/// `_write_waveform_to_wav`).
pub fn write_wav_pcm16(
    path: &Path,
    channels: &[Vec<f32>],
    sample_rate: u32,
    mono: bool,
) -> Result<usize, Error> {
    let channel_count = channels.len();
    if channel_count == 0 {
        return Err(Error::new(Code::OutputFileError, "no audio channels to write"));
    }
    let frame_count = channels.iter().map(|c| c.len()).min().unwrap_or(0);
    let out_channels = if mono { 1 } else { channel_count };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| {
            Error::new(Code::OutputFileError, "failed to create output directory").with_details(
                serde_json::json!({ "folder": parent.display().to_string(), "source": source.to_string() }),
            )
        })?;
    }
    let spec = hound::WavSpec {
        channels: out_channels as u16,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(path, spec).map_err(|source| {
        Error::new(Code::OutputFileError, "failed to create WAV file").with_details(
            serde_json::json!({ "file": path.display().to_string(), "source": source.to_string() }),
        )
    })?;
    let to_sample = |value: f32| -> i16 {
        let clipped = value.clamp(-1.0, 1.0) * 32767.0;
        clipped.round() as i16
    };
    for frame in 0..frame_count {
        if mono {
            let mixed: f32 =
                channels.iter().map(|channel| channel[frame]).sum::<f32>() / channel_count as f32;
            writer.write_sample(to_sample(mixed)).map_err(wav_error(path))?;
        } else {
            for channel in channels {
                writer.write_sample(to_sample(channel[frame])).map_err(wav_error(path))?;
            }
        }
    }
    writer.finalize().map_err(wav_error(path))?;
    Ok(frame_count)
}

fn wav_error(path: &Path) -> impl Fn(hound::Error) -> Error + '_ {
    move |source| {
        Error::new(Code::OutputFileError, "failed to write WAV data").with_details(
            serde_json::json!({ "file": path.display().to_string(), "source": source.to_string() }),
        )
    }
}

/// Read a WAV file into (channel-major f32 samples, sample_rate), resampling
/// to `target_rate` with linear interpolation when needed (reference audio
/// path; the codec expects 48 kHz stereo).
pub fn read_wav_f32(path: &Path, target_rate: u32, target_channels: usize) -> Result<(Vec<Vec<f32>>, u32), Error> {
    let mut reader = hound::WavReader::open(path).map_err(|source| {
        Error::new(Code::PromptAudioUnsupported, "failed to read WAV file").with_details(
            serde_json::json!({ "file": path.display().to_string(), "source": source.to_string() }),
        )
    })?;
    let spec = reader.spec();
    let source_rate = spec.sample_rate;
    let source_channels = spec.channels as usize;
    let frames: Vec<Vec<f32>> = if spec.sample_format == hound::SampleFormat::Float {
        reader
            .samples::<f32>()
            .collect::<Result<Vec<f32>, _>>()
            .map_err(|source| {
                Error::new(Code::PromptAudioUnsupported, "failed to read float samples").with_details(
                    serde_json::json!({ "source": source.to_string() }),
                )
            })?
            .chunks(source_channels)
            .map(|chunk| chunk.to_vec())
            .collect()
    } else {
        let max_value = (1i64 << (spec.bits_per_sample - 1)) as f32;
        reader
            .samples::<i32>()
            .map(|sample| sample.map(|s| s as f32 / max_value))
            .collect::<Result<Vec<f32>, _>>()
            .map_err(|source| {
                Error::new(Code::PromptAudioUnsupported, "failed to read int samples").with_details(
                    serde_json::json!({ "source": source.to_string() }),
                )
            })?
            .chunks(source_channels)
            .map(|chunk| chunk.to_vec())
            .collect()
    };
    if frames.is_empty() {
        return Err(Error::new(Code::PromptAudioInvalid, "reference audio is empty"));
    }
    // Channel conversion.
    let mut channel_data: Vec<Vec<f32>> = vec![Vec::with_capacity(frames.len()); target_channels];
    for frame in &frames {
        for (target, value) in channel_data.iter_mut().zip(frame.iter()) {
            target.push(*value);
        }
        if frame.len() < target_channels {
            for channel in channel_data.iter_mut().skip(frame.len()) {
                channel.push(*frame.last().unwrap_or(&0.0));
            }
        }
    }
    // Resample (linear interpolation).
    if source_rate != target_rate {
        let ratio = target_rate as f64 / source_rate as f64;
        let output_frames = ((channel_data[0].len() as f64) * ratio).round() as usize;
        for channel in channel_data.iter_mut() {
            let input = channel.clone();
            let mut resampled = Vec::with_capacity(output_frames);
            for index in 0..output_frames {
                let position = index as f64 / ratio;
                let left = position.floor() as usize;
                let right = (left + 1).min(input.len() - 1);
                let fraction = (position - left as f64) as f32;
                resampled.push(input[left] * (1.0 - fraction) + input[right] * fraction);
            }
            *channel = resampled;
        }
    }
    Ok((channel_data, target_rate))
}
