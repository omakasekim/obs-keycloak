use hound::{SampleFormat, WavReader, WavSpec, WavWriter};
use std::path::Path;

pub struct Audio {
    pub spec: WavSpec,
    /// One vector for each channel, all of the same length, full scale = 1.0.
    pub channels: Vec<Vec<f32>>,
}

fn int_scale(bits: u16) -> f64 {
    (1u64 << (bits - 1)) as f64
}

fn check_spec(spec: &WavSpec) -> Result<(), String> {
    if spec.channels == 0 {
        return Err("the WAV header says 0 channels".into());
    }
    match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Int, 8..=32) | (SampleFormat::Float, 32) => Ok(()),
        (format, bits) => Err(format!("unsupported sample format: {bits}-bit {format:?}")),
    }
}

pub fn read(path: &Path) -> Result<Audio, String> {
    let mut reader = WavReader::open(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let spec = reader.spec();
    check_spec(&spec)?;
    let interleaved: Vec<f32> = match spec.sample_format {
        SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<_, _>>()
            .map_err(|e| format!("cannot decode {}: {e}", path.display()))?,
        SampleFormat::Int => {
            let scale = int_scale(spec.bits_per_sample);
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| (v as f64 / scale) as f32))
                .collect::<Result<_, _>>()
                .map_err(|e| format!("cannot decode {}: {e}", path.display()))?
        }
    };
    let count = spec.channels as usize;
    if !interleaved.len().is_multiple_of(count) {
        return Err(format!("{} ends in the middle of a frame", path.display()));
    }
    let mut channels = vec![Vec::with_capacity(interleaved.len() / count); count];
    for frame in interleaved.chunks_exact(count) {
        for (channel, &sample) in channels.iter_mut().zip(frame) {
            channel.push(sample);
        }
    }
    Ok(Audio { spec, channels })
}

pub fn write(path: &Path, spec: WavSpec, channels: &[Vec<f32>]) -> Result<(), String> {
    check_spec(&spec)?;
    if channels.len() != spec.channels as usize {
        return Err(format!(
            "{} channels to write, the header says {}",
            channels.len(),
            spec.channels
        ));
    }
    let frames = channels.first().map_or(0, Vec::len);
    if channels.iter().any(|c| c.len() != frames) {
        return Err("channels of different lengths".into());
    }
    let fail = |e: hound::Error| format!("cannot write {}: {e}", path.display());
    let mut writer = WavWriter::create(path, spec).map_err(fail)?;
    match spec.sample_format {
        SampleFormat::Float => {
            for i in 0..frames {
                for channel in channels {
                    writer.write_sample(channel[i]).map_err(fail)?;
                }
            }
        }
        SampleFormat::Int => {
            let scale = int_scale(spec.bits_per_sample);
            for i in 0..frames {
                for channel in channels {
                    let v = (channel[i] as f64 * scale).round().clamp(-scale, scale - 1.0);
                    writer.write_sample(v as i32).map_err(fail)?;
                }
            }
        }
    }
    writer.finalize().map_err(fail)
}
