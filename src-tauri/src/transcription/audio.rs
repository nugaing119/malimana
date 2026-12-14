use std::path::Path;
use tokio::sync::watch;

pub(super) fn prepare_mono(
    input: &Path,
    output: &Path,
    stop: &watch::Receiver<bool>,
) -> Result<u64, String> {
    const FAILED: &str =
        "전사용 오디오를 변환하지 못했습니다. 파일 형식과 남은 디스크 공간을 확인해 주세요.";
    let mut reader = hound::WavReader::open(input).map_err(|_| FAILED)?;
    let spec = reader.spec();
    if spec.sample_rate != 16000
        || spec.bits_per_sample != 16
        || spec.sample_format != hound::SampleFormat::Int
        || spec.channels == 0
    {
        return Err(FAILED.into());
    }
    let frames = reader.duration();
    let duration_ms = u64::from(frames) * 1000 / 16000;
    if duration_ms == 0 {
        return Err("전사할 오디오가 비어 있습니다.".into());
    }
    if spec.channels == 1 {
        drop(reader);
        std::fs::rename(input, output).map_err(|_| FAILED)?;
        return Ok(duration_ms);
    }
    let mut writer = hound::WavWriter::create(
        output,
        hound::WavSpec {
            channels: 1,
            ..spec
        },
    )
    .map_err(|_| FAILED)?;
    let mut samples = reader.samples::<i16>();
    for frame in 0..frames {
        if frame % 8192 == 0 && (*stop.borrow() || stop.has_changed().is_err()) {
            return Err(super::CANCELLED.into());
        }
        let mut sum = 0_i64;
        for _ in 0..spec.channels {
            sum += i64::from(samples.next().ok_or(FAILED)?.map_err(|_| FAILED)?);
        }
        writer
            .write_sample((sum / i64::from(spec.channels)) as i16)
            .map_err(|_| FAILED)?;
    }
    writer.finalize().map_err(|_| FAILED)?;
    drop(reader);
    std::fs::remove_file(input).map_err(|_| FAILED)?;
    Ok(duration_ms)
}

// Hash PCM samples only, so container headers and the original file name do not affect relinking.
pub(super) fn pcm_hash(path: &Path, stop: &watch::Receiver<bool>) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::{BufReader, Read};
    let failed = "전사 오디오 지문을 확인하지 못했습니다.";
    let mut input = BufReader::new(std::fs::File::open(path).map_err(|_| failed)?);
    let count = {
        let r = hound::WavReader::new(&mut input).map_err(|_| failed)?;
        u64::from(r.len()) * 2
    };
    let mut stream = input.take(count);
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1024 * 1024];
    loop {
        if *stop.borrow() || stop.has_changed().is_err() {
            return Err(super::CANCELLED.into());
        }
        let n = stream.read(&mut buf).map_err(|_| failed)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    if stream.limit() != 0 {
        return Err(failed.into());
    }
    Ok(hex::encode(hash.finalize()))
}

// Whisper can invent text throughout long, digitally silent gaps. Only skip
// exact PCM zero runs. A quiet speaker, room tone or any nonzero sample remains input.
pub(super) fn whisper_ranges(
    path: &Path,
    stop: &watch::Receiver<bool>,
) -> Result<(u32, Vec<std::ops::Range<u32>>), String> {
    const GAP: u32 = 5 * 16000;
    const PAD: u32 = 3200;
    const FAILED: &str = "오디오의 무음 구간을 확인하지 못했습니다.";
    let mut reader = hound::WavReader::open(path).map_err(|_| FAILED)?;
    let total = reader.duration();
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut last: Option<u32> = None;
    for (i, value) in reader.samples::<i16>().enumerate() {
        let pos = i as u32;
        if pos.is_multiple_of(8192) && *stop.borrow() {
            return Err(super::CANCELLED.into());
        }
        if value.map_err(|_| FAILED)? == 0 {
            continue;
        }
        if let Some(prev) = last {
            if pos - prev > GAP {
                ranges.push(start..(prev + PAD + 1).min(total));
                start = pos.saturating_sub(PAD) / 16 * 16;
            }
        } else if pos >= GAP {
            start = (pos - PAD) / 16 * 16;
        }
        last = Some(pos);
    }
    if let Some(last) = last {
        let end = if total - last > GAP {
            last + 1 + PAD
        } else {
            total
        };
        ranges.push(start..end);
    }
    Ok((total, ranges))
}

pub(super) fn copy_range(
    input: &Path,
    output: &Path,
    range: std::ops::Range<u32>,
    stop: &watch::Receiver<bool>,
) -> Result<bool, String> {
    const FAILED: &str = "처리할 오디오 구간을 준비하지 못했습니다.";
    let mut reader = hound::WavReader::open(input).map_err(|_| FAILED)?;
    reader.seek(range.start).map_err(|_| FAILED)?;
    let mut writer = hound::WavWriter::create(output, reader.spec()).map_err(|_| FAILED)?;
    let mut silent = true;
    for (i, value) in reader.samples::<i16>().take(range.len()).enumerate() {
        if i % 8192 == 0 && *stop.borrow() {
            return Err(super::CANCELLED.into());
        }
        let value = value.map_err(|_| FAILED)?;
        silent &= value == 0;
        writer.write_sample(value).map_err(|_| FAILED)?;
    }
    writer.finalize().map_err(|_| FAILED)?;
    Ok(silent)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whisper_keeps_even_one_bit_of_signal_on_both_sides_of_long_digital_silence() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("quiet.wav");
        let mut writer = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 1,
                sample_rate: 16000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for sample in 0..20 * 16000 {
            let value = if sample == 6 * 16000 || sample == 12 * 16000 {
                1_i16
            } else {
                0
            };
            writer.write_sample(value).unwrap();
        }
        writer.finalize().unwrap();
        let (_tx, stop) = watch::channel(false);
        let (total, ranges) = whisper_ranges(&path, &stop).unwrap();
        assert_eq!(total, 320000);
        assert_eq!(ranges, [92800..99201, 188800..195201]);
    }

    #[test]
    fn retains_right_only_speech_and_handles_already_mono_pcm() {
        for (channels, expected) in [(1, 10000), (2, 5000)] {
            let dir = tempfile::tempdir().unwrap();
            let input = dir.path().join("decoded.wav");
            let out = dir.path().join("input.wav");
            let spec = hound::WavSpec {
                channels,
                sample_rate: 16000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut w = hound::WavWriter::create(&input, spec).unwrap();
            for _ in 0..1600 {
                if channels == 2 {
                    w.write_sample(0_i16).unwrap();
                }
                w.write_sample(10000_i16).unwrap();
            }
            w.finalize().unwrap();
            let (_tx, rx) = watch::channel(false);
            assert_eq!(prepare_mono(&input, &out, &rx).unwrap(), 100);
            let mut r = hound::WavReader::open(&out).unwrap();
            assert_eq!(r.spec().channels, 1);
            assert!(r.samples::<i16>().all(|v| v.unwrap() == expected));
            assert!(!input.exists());
        }
    }
}
