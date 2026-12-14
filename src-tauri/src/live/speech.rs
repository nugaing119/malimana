use std::{collections::VecDeque, time::Instant};

pub(super) const RATE: usize = 16_000;
const FRAME: usize = RATE / 50;
const LEAD: usize = 8 * FRAME;
const PAUSE: usize = 28;
// Try once during 240–320 ms of quiet, after 160 ms of digital silence.
const EARLY_WINDOW: std::ops::RangeInclusive<usize> = 12..=16;
const DIGITAL_SILENCE: usize = 8 * FRAME;
const DECAY_BAND: usize = 7; // 140 ms per band
const ROOM_PAUSE: usize = 3 * DECAY_BAND;
// After a long Korean clause only, accept 280 ms of quiet with an isolated click.
// Two active frames or any strong frame in the last 100 ms defer the cut.
const SOFT_PAUSE: usize = 14;
// A quiet syllable is not necessarily a pause: require 6 dB of margin.
const BREAK_RMS: f32 = MAX_VOICE_RMS / 2.;
const SOFT_AFTER: usize = RATE * 56 / 10;
const MIN_VOICE: usize = 8;
const MAX: usize = 8 * RATE;
pub(super) const OVERLAP: usize = 12 * RATE / 5;
const LEADING_CONTEXT_MS: u32 = 400;
const END_CONTEXT_MS: u32 = 500;
// End of the previous window's published audio in the next window's time base.
pub(super) const SHARED_END_MS: u32 = (OVERLAP * 1000 / RATE) as u32 - END_CONTEXT_MS;
const FIRST_PREVIEW: usize = 6 * RATE / 5;
const PREVIEW_STEP: usize = 4 * RATE / 5;
// During a pause the draft only adds silence. A resumed voice is eligible
// immediately, since a suppressed draft doesn't consume the preview slot.
const PREVIEW_QUIET_FRAMES: usize = 5;
const PREVIEW_CUTOFF: usize = MAX - END_CONTEXT_MS as usize * (RATE / 1000);
const MIN_VOICE_RMS: f32 = 0.002;
const MAX_VOICE_RMS: f32 = 0.009;
const NOISE_POWER_RATIO: f32 = 4.0;
const NOISE_RISE: f32 = 0.004;
const NOISE_FALL: f32 = 0.08;
const REPLY_GAP_FRAMES: usize = 4;
const MAX_REPLY_FRAMES: usize = 31;
const MIN_REPLY_ONSET_FRAMES: usize = 30;

pub(super) struct Utterance {
    pub(super) pcm: Vec<i16>,
    pub(super) last_voice: Instant,
    // Window-relative ownership. The remaining audio is context for Whisper.
    pub(super) from_ms: u32,
    pub(super) until_ms: Option<u32>,
}

impl Utterance {
    pub(super) fn owned_first_window(&self) -> Option<&[i16]> {
        if self.from_ms != 0 {
            return None;
        }
        self.pcm.get(..self.until_ms? as usize * (RATE / 1000))
    }

    // An early complete preview may remain unchanged while another voice
    // starts speaking. Re-use the original PCM with two different lead-ins.
    // Ignore brief replies, clicks, low noise, pauses and overlap windows.
    pub(super) fn sustained_tail(&self, preview_end: usize) -> Option<(&[i16], &[i16])> {
        if self.from_ms != 0 || self.until_ms.is_some() || preview_end < FIRST_PREVIEW {
            return None;
        }
        let tail = self.pcm.get(preview_end..)?;
        if !(RATE * 2..=RATE * 4).contains(&tail.len()) {
            return None;
        }
        let active = |chunk: &&[i16]| {
            frame_power(chunk.iter().map(|x| f32::from(*x) / 32768.0)) >= MAX_VOICE_RMS.powi(2)
        };
        let strong = tail[RATE / 2..]
            .chunks_exact(FRAME)
            .filter(active)
            .take(24)
            .count();
        if strong < 24 {
            return None;
        }
        Some((
            &self.pcm[preview_end - 25 * FRAME..],
            &self.pcm[preview_end - 10 * FRAME..],
        ))
    }

    pub(super) fn short_reply_tail(&self) -> Option<&[i16]> {
        if self.from_ms != 0 || self.until_ms.is_some() {
            return None;
        }
        let threshold = MIN_VOICE_RMS.powi(2);
        let voiced: Vec<_> = self
            .pcm
            .chunks_exact(FRAME)
            .map(|frame| {
                frame_power(frame.iter().map(|sample| f32::from(*sample) / 32768.0)) >= threshold
            })
            .collect();
        let end = voiced.iter().rposition(|voice| *voice)? + 1;
        if voiced.len() - end < MIN_VOICE {
            return None;
        }
        // Only look for a short final burst separated from the previous speech by a lull.
        let earliest = end.saturating_sub(MAX_REPLY_FRAMES);
        let mut cursor = end;
        while cursor > earliest {
            if voiced[cursor - 1] {
                cursor -= 1;
                continue;
            }
            let onset = cursor;
            while cursor > 0 && !voiced[cursor - 1] {
                cursor -= 1;
            }
            if onset - cursor >= REPLY_GAP_FRAMES {
                return (cursor > 0
                    && onset > MIN_REPLY_ONSET_FRAMES
                    && voiced[onset..end].iter().filter(|&&voice| voice).count() >= MIN_VOICE)
                    .then(|| &self.pcm[(onset - REPLY_GAP_FRAMES) * FRAME..]);
            }
        }
        None
    }
}

// Use the same bounded history for steady noise and fading room reflections.
// Only the pause decision changes. Never filter the PCM.
#[derive(Default)]
struct BackgroundPause {
    levels: VecDeque<(f32, Instant)>,
    last_rollover: Option<Instant>,
}

impl BackgroundPause {
    // A reverberant tail can consume the beginning of a real pause. Compare
    // three equal time bands once, while all frames are below the voice gate.
    fn fading_room_tail(&self) -> bool {
        if self.levels.len() < ROOM_PAUSE + MIN_VOICE {
            return false;
        }
        let mut bands = [0.; 3];
        let mut recent = self.levels.iter().rev();
        for band in bands.iter_mut().rev() {
            *band = recent
                .by_ref()
                .take(DECAY_BAND)
                .map(|(p, _)| p)
                .sum::<f32>()
                / DECAY_BAND as f32;
        }
        let [start, middle, end] = bands;
        // Require measurable energy in the first two bands, at least 3 dB
        // decay per step and no returning voice in the last 60 ms.
        start >= MIN_VOICE_RMS.powi(2)
            && middle >= (MIN_VOICE_RMS / 4.).powi(2)
            && start >= 2. * middle
            && middle >= 2. * end
            && end <= MIN_VOICE_RMS.powi(2)
            && self
                .levels
                .iter()
                .rev()
                .take(3)
                .all(|(p, _)| *p < MIN_VOICE_RMS.powi(2))
            && recent
                .filter(|(p, _)| *p >= (MAX_VOICE_RMS * 2.).powi(2))
                .take(MIN_VOICE)
                .count()
                == MIN_VOICE
    }

    fn observe(&mut self, power: f32, received: Instant) -> Option<(Instant, f32)> {
        const LOOKBACK: usize = 75; // 1.5 seconds before the candidate pause.
        const MEAN_CONTRAST: f32 = 8.0; // about 9 dB over the plateau
        const FRAME_CONTRAST: f32 = 5.0;
        const MAX_SPREAD: f32 = 3.5;
        if self.levels.len() == PAUSE + LOOKBACK {
            self.levels.pop_front();
        }
        self.levels.push_back((power, received));
        if self.levels.len() < PAUSE + MIN_VOICE || power < MAX_VOICE_RMS.powi(2) {
            return None;
        }
        let split = self.levels.len() - PAUSE;
        let mut low = power;
        let mut high = power;
        let mut sum = 0.;
        for &(p, _) in self.levels.iter().rev().take(PAUSE) {
            low = low.min(p);
            high = high.max(p);
            if low < MAX_VOICE_RMS.powi(2) || high > low * MAX_SPREAD {
                return None;
            }
            sum += p;
        }
        let bed = sum / PAUSE as f32;
        let recent = self.levels.iter().take(split);
        let mut speech_power = 0.;
        let mut strong = 0;
        for &(p, _) in recent {
            speech_power += p;
            if p >= FRAME_CONTRAST * bed {
                strong += 1;
            }
        }
        // Require both sustained contrast and enough louder frames to reject clicks.
        if strong < MIN_VOICE || speech_power < MEAN_CONTRAST * bed * split as f32 {
            return None;
        }
        let last = self.levels[split - 1].1;
        Some((
            self.last_rollover
                .map_or(last, |previous| last.max(previous)),
            bed,
        ))
    }
}

#[derive(Default)]
pub(super) struct Speech {
    background: BackgroundPause,
    brief_reply_power_threshold: Option<f32>,
    lead: VecDeque<i16>,
    frame: Vec<f32>,
    utterance: Vec<i16>,
    voiced: usize,
    quiet: usize,
    above_break_level: u16,
    noise_power: f32,
    normal_voice: bool,
    previous_frame_strong: bool,
    last_voice: Option<Instant>,
    from_ms: u32,
    last_preview: usize,
    predicted_end: bool,
}

impl Speech {
    pub(super) fn feed_cohere(
        &mut self,
        audio: &[f32],
        received: Instant,
        send: impl FnMut(Utterance),
    ) {
        self.feed_inner(audio, received, true, send);
    }

    pub(super) fn feed(&mut self, audio: &[f32], received: Instant, send: impl FnMut(Utterance)) {
        self.feed_inner(audio, received, false, send);
    }

    fn feed_inner(
        &mut self,
        mut audio: &[f32],
        received: Instant,
        adaptive: bool,
        mut send: impl FnMut(Utterance),
    ) {
        while !audio.is_empty() {
            let count = (FRAME - self.frame.len()).min(audio.len());
            self.frame.extend_from_slice(&audio[..count]);
            audio = &audio[count..];
            if self.frame.len() != FRAME {
                continue;
            }
            let power = frame_power(self.frame.iter().copied());
            let strong = power >= MAX_VOICE_RMS.powi(2);
            if !self.normal_voice && self.previous_frame_strong && strong {
                self.normal_voice = true;
                // Preserve the normal onset when the quiet lead-in never formed speech on its own.
                if self.voiced <= MIN_VOICE && self.from_ms == 0 {
                    let discard = self.utterance.len().saturating_sub(LEAD + FRAME);
                    self.utterance.drain(..discard);
                    self.voiced = 1;
                }
            }
            self.previous_frame_strong = strong;
            let voice = strong || (!self.normal_voice && power >= self.quiet_voice_threshold());
            // Let brief speech peaks through while adapting to steady background audio.
            let rate = if power > self.noise_power {
                NOISE_RISE
            } else {
                NOISE_FALL
            };
            // Learn steady low-level noise even when it initially crosses the
            // quiet threshold, without using loud syllables as the noise floor.
            if !adaptive || !strong {
                self.noise_power += (power - self.noise_power) * rate;
            }
            if voice {
                if self.utterance.is_empty() {
                    self.utterance.extend(self.lead.drain(..));
                }
                self.voiced += 1;
                self.quiet = 0;
                self.last_voice = Some(received);
            }
            if self.utterance.is_empty() {
                let remove = (self.lead.len() + FRAME).saturating_sub(LEAD);
                self.lead.drain(..remove);
                self.lead.extend(self.frame.drain(..).map(pcm16));
                continue;
            }
            if !voice {
                self.quiet += 1;
            }
            self.utterance.extend(self.frame.drain(..).map(pcm16));
            self.above_break_level =
                (self.above_break_level << 1) | u16::from(power >= BREAK_RMS.powi(2));
            let natural_break = adaptive
                && self.normal_voice
                && self.utterance.len() >= SOFT_AFTER
                && self.above_break_level & 0b11111 == 0
                && (self.above_break_level & ((1 << SOFT_PAUSE) - 1)).count_ones() <= 1;
            let steady_break = if adaptive && self.normal_voice {
                self.background.observe(power, received)
            } else {
                None
            };
            if let Some((last_voice, _)) = steady_break {
                self.last_voice = Some(last_voice);
            }
            let room_break = adaptive
                && self.normal_voice
                && self.quiet == ROOM_PAUSE
                && self.background.fading_room_tail();
            let complete =
                if self.quiet >= PAUSE || natural_break || steady_break.is_some() || room_break {
                    let clip = self.finish();
                    self.brief_reply_power_threshold = steady_break
                        .map(|(_, bed)| 2. * bed)
                        .or_else(|| (room_break || natural_break).then(|| MAX_VOICE_RMS.powi(2)));
                    clip
                } else if self.utterance.len() >= MAX {
                    self.rollover()
                } else {
                    None
                };
            if let Some(clip) = complete {
                send(clip);
            }
        }
    }

    // A system stream often goes to exact digital zero between speakers.
    // Prepare at most one candidate per utterance, without moving its real
    // boundary. The receiver must verify every padded sample before reuse.
    pub(super) fn silent_end(&mut self) -> Option<(Utterance, usize)> {
        let observed = self.utterance.len();
        if self.predicted_end
            || self.from_ms != 0
            || !self.normal_voice
            || self.voiced < MIN_VOICE
            || observed < FIRST_PREVIEW
            || !EARLY_WINDOW.contains(&self.quiet)
            || self.utterance[observed - DIGITAL_SILENCE..]
                .iter()
                .any(|&s| s != 0)
        {
            return None;
        }
        let expected = observed + (PAUSE - self.quiet) * FRAME;
        if expected >= MAX {
            return None;
        }
        let last_voice = self.last_voice?;
        let mut pcm = Vec::with_capacity(expected);
        pcm.extend_from_slice(&self.utterance);
        pcm.resize(expected, 0);
        self.predicted_end = true;
        Some((
            Utterance {
                pcm,
                last_voice,
                from_ms: 0,
                until_ms: None,
            },
            observed,
        ))
    }

    pub(super) fn preview(&mut self) -> Option<Utterance> {
        let len = self.utterance.len();
        let target = if self.last_preview == 0 {
            FIRST_PREVIEW
        } else {
            self.last_preview + PREVIEW_STEP
        };
        if len < target
            || self.voiced < MIN_VOICE
            || self.quiet >= PREVIEW_QUIET_FRAMES
            || len >= PREVIEW_CUTOFF
        {
            return None;
        }
        let last_voice = self.last_voice?;
        self.last_preview = len;
        Some(Utterance {
            pcm: self.utterance.clone(),
            last_voice,
            from_ms: self.from_ms,
            until_ms: None,
        })
    }

    pub(super) fn finish(&mut self) -> Option<Utterance> {
        let current = std::mem::take(self);
        self.noise_power = current.noise_power;
        // A new background cut must not drop a brief reply immediately before
        // stop. Require a sustained rise above the fan, or ordinary voice
        // strength after a fading tail or the earlier long-clause pause.
        let last_voice = current.last_voice?;
        if current.voiced < MIN_VOICE {
            let threshold = current.brief_reply_power_threshold?;
            let brief_reply = current
                .utterance
                .chunks_exact(FRAME)
                .filter(|frame| {
                    frame_power(frame.iter().map(|&x| f32::from(x) / 32768.)) >= threshold
                })
                .take(MIN_VOICE / 2)
                .count()
                >= MIN_VOICE / 2;
            if !brief_reply {
                return None;
            }
        }
        Some(Utterance {
            pcm: current.utterance,
            last_voice,
            from_ms: current.from_ms,
            until_ms: None,
        })
    }

    fn rollover(&mut self) -> Option<Utterance> {
        let quiet = self.quiet;
        let normal_voice = self.normal_voice;
        let previous_frame_strong = self.previous_frame_strong;
        let tail = self.utterance[MAX - OVERLAP..].to_vec();
        let mut background = std::mem::take(&mut self.background);
        let mut clip = self.finish()?;
        // An eight-second rollover is still part of the same utterance.
        background.last_rollover = Some(clip.last_voice);
        self.background = background;
        // Token times are approximate at the window edges. Leave a shared
        // decoded portion and reconcile repeated words when joining results.
        clip.until_ms = Some((MAX / (RATE / 1000)) as u32 - END_CONTEXT_MS);
        self.from_ms = LEADING_CONTEXT_MS;
        self.last_preview = tail.len();
        self.normal_voice = normal_voice;
        self.previous_frame_strong = previous_frame_strong;
        let lead_samples = LEADING_CONTEXT_MS as usize * (RATE / 1000);
        let threshold = if self.normal_voice {
            MAX_VOICE_RMS.powi(2)
        } else {
            self.quiet_voice_threshold()
        };
        self.voiced = tail[lead_samples..]
            .chunks_exact(FRAME)
            .filter(|samples| {
                frame_power(samples.iter().map(|sample| f32::from(*sample) / 32768.0)) >= threshold
            })
            .count();
        self.last_voice = Some(clip.last_voice);
        self.quiet = quiet;
        self.utterance = tail;
        Some(clip)
    }

    fn quiet_voice_threshold(&self) -> f32 {
        (self.noise_power * NOISE_POWER_RATIO).clamp(MIN_VOICE_RMS.powi(2), MAX_VOICE_RMS.powi(2))
    }
}

fn frame_power(frame: impl Iterator<Item = f32>) -> f32 {
    frame.map(|x| x * x).sum::<f32>() / FRAME as f32
}

fn pcm16(value: f32) -> i16 {
    (value.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room_tail() -> Vec<f32> {
        (0..ROOM_PAUSE)
            .flat_map(|n| [0.008 * 0.84_f32.powi(n as i32); FRAME])
            .collect()
    }

    fn assert_pause_preserves_pcm(pcm: Vec<f32>, last_voice_ms: u64) {
        let mut speech = Speech::default();
        let mut clips = Vec::new();
        let start = Instant::now();
        for (n, frame) in pcm.chunks(FRAME).enumerate() {
            speech.feed_cohere(
                frame,
                start + std::time::Duration::from_millis(20 * n as u64),
                |c| clips.push(c),
            );
        }
        clips.push(speech.finish().unwrap());
        assert_eq!(clips.len(), 2);
        assert_eq!(
            clips[0].last_voice,
            start + std::time::Duration::from_millis(last_voice_ms)
        );
        assert!(clips.iter().all(|c| c.until_ms.is_none()));
        assert_eq!(
            clips.into_iter().flat_map(|c| c.pcm).collect::<Vec<_>>(),
            pcm.into_iter().map(pcm16).collect::<Vec<_>>()
        );
    }

    #[test]
    fn room_pause_separates_sentences_without_changing_pcm_or_voice_time() {
        let mut audio = vec![0.12; 2 * RATE];
        audio.extend(room_tail());
        audio.extend(vec![0.14; RATE]);
        assert_pause_preserves_pcm(audio, 1980);
    }

    #[test]
    fn room_pause_requires_cohere_and_a_fading_tail_after_speech() {
        let t = Instant::now();
        let mut resumed = room_tail();
        resumed[(ROOM_PAUSE - 1) * FRAME..].fill(0.0021);
        for tail in [
            vec![0.; FRAME * ROOM_PAUSE],
            vec![0.003; FRAME * ROOM_PAUSE],
            room_tail()[..(ROOM_PAUSE - 1) * FRAME].to_vec(),
            resumed,
        ] {
            let mut s = Speech::default();
            s.feed_cohere(&vec![0.12; RATE * 2], t, |_| unreachable!());
            s.feed_cohere(&tail, t, |_| panic!("not a complete decay"));
        }
        let mut soft = Speech::default();
        soft.feed_cohere(&vec![0.011; RATE * 2], t, |_| unreachable!());
        soft.feed_cohere(&room_tail(), t, |_| panic!("weak preceding speech"));
        let mut s = Speech::default();
        s.feed(&vec![0.12; RATE * 2], t, |_| unreachable!());
        s.feed(&room_tail(), t, |_| panic!("ordinary path"));
    }

    fn assert_short_reply(speech_seconds: usize, tail: &[f32], reply: f32) {
        for (frames, expected) in [(5, true), (1, false)] {
            let t = Instant::now();
            let mut speech = Speech::default();
            let mut clips = 0;
            speech.feed_cohere(&vec![0.15; speech_seconds * RATE], t, |_| unreachable!());
            speech.feed_cohere(tail, t, |_| clips += 1);
            assert_eq!(clips, 1);
            speech.feed_cohere(&vec![reply; frames * FRAME], t, |_| unreachable!());
            assert_eq!(
                speech.finish().is_some(),
                expected,
                "after {speech_seconds}s"
            );
        }
    }

    #[test]
    fn room_pause_preserves_a_short_reply_at_stop_without_admitting_clicks() {
        assert_short_reply(1, &room_tail(), 0.010);
        assert_short_reply(6, &room_tail(), 0.010);
    }

    // A 120 Hz fan plus low broadband rumble, always above the absolute gate.
    fn fan_frames(count: usize) -> Vec<f32> {
        let mut seed = 42_u32;
        (0..count * FRAME)
            .map(|i| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let noise = (seed >> 8) as f32 / 16777216.0 - 0.5;
                let t = i as f32 / RATE as f32;
                0.05 * (std::f32::consts::TAU * 120. * t).sin()
                    * (1. + 0.12 * (std::f32::consts::TAU * 3. * t).sin())
                    + 0.025 * noise
            })
            .collect()
    }

    #[test]
    fn cohere_korean_fan_pause_separates_sentences_and_preserves_samples() {
        let mut pcm = vec![0.16; RATE * 3];
        pcm.extend(fan_frames(PAUSE));
        pcm.extend(vec![0.12; RATE * 2]);
        assert_pause_preserves_pcm(pcm, 2980);
    }

    #[test]
    fn fan_pause_spanning_rollover_closes_without_reversing_time() {
        let mut s = Speech::default();
        let mut parts = Vec::new();
        let mut pcm = vec![0.2; MAX - 10 * FRAME];
        pcm.extend(fan_frames(PAUSE));
        let t = Instant::now();
        for (i, f) in pcm.chunks(FRAME).enumerate() {
            s.feed_cohere(
                f,
                t + std::time::Duration::from_millis(i as u64 * 20),
                |c| parts.push(c),
            );
        }
        assert_eq!(parts.len(), 2);
        assert!(parts[0].until_ms.is_some());
        assert!(parts[1].from_ms > 0 && parts[1].until_ms.is_none());
        assert!(parts[1].last_voice >= parts[0].last_voice);
    }

    #[test]
    fn fan_pause_supports_a_brief_last_reply_but_not_a_click() {
        assert_short_reply(1, &fan_frames(PAUSE), 0.16);
    }

    #[test]
    fn fan_pause_keeps_the_existing_window_if_levels_are_too_close() {
        let mut s = Speech::default();
        let t = Instant::now();
        s.feed_cohere(&[0.095; FRAME * 70], t, |_| unreachable!());
        s.feed_cohere(&fan_frames(PAUSE), t, |_| {
            panic!("weak contrast must not trigger a split")
        });
    }

    #[test]
    fn cohere_korean_fan_pause_requires_contrast_and_a_full_pause() {
        let mut s = Speech::default();
        let t = Instant::now();
        let mut parts = vec![];
        s.feed_cohere(&fan_frames(90), t, |c| parts.push(c));
        s.feed_cohere(&vec![0.2; RATE], t, |c| parts.push(c));
        s.feed_cohere(&fan_frames(PAUSE - 1), t, |c| parts.push(c));
        s.feed_cohere(&vec![0.21; RATE], t, |c| parts.push(c));
        assert!(parts.is_empty());
        let mut other = Speech::default();
        other.feed(&vec![0.18; RATE], t, |c| parts.push(c));
        other.feed(&fan_frames(PAUSE + 4), t, |c| parts.push(c));
        assert!(parts.is_empty());
    }

    #[test]
    fn cohere_korean_uses_a_short_break_after_sustained_speech_but_keeps_the_final_word() {
        let mut s = Speech::default();
        let mut parts = Vec::new();
        let t = Instant::now();
        for index in 0..300 {
            s.feed_cohere(
                &[0.2; FRAME],
                t + std::time::Duration::from_millis(index * 20),
                |c| parts.push(c),
            );
        }
        // A one-frame click in the middle must not extend a long clause.
        for step in 0..14 {
            let level = if step == 6 { 0.016 } else { 0.001 };
            s.feed_cohere(&[level; FRAME], t, |c| parts.push(c));
        }
        assert_eq!(parts.len(), 1);
        assert!(parts[0].until_ms.is_none());
        assert_eq!(parts[0].pcm.len(), 314 * FRAME);
        for _ in 0..12 {
            s.feed_cohere(&[0.035; FRAME], t, |c| parts.push(c));
        }
        let last = s.finish().unwrap();
        assert!(last.pcm.iter().any(|&n| n > 1000));
        assert_eq!(last.from_ms, 0);
    }

    #[test]
    fn cohere_korean_short_hesitations_and_quiet_speech_are_not_early_endings() {
        for (length, voice) in [(2, 0.2), (6, 0.004)] {
            let mut s = Speech::default();
            let mut parts = Vec::new();
            let t = Instant::now();
            // Modulated quiet syllables, distinct from a constant noise floor.
            for index in 0..length * 50 {
                let level = if index % 12 < 6 { voice } else { 0.0005 };
                s.feed_cohere(&[level; FRAME], t, |c| parts.push(c));
            }
            s.feed_cohere(&vec![0.; FRAME * 16], t, |c| parts.push(c));
            assert!(parts.is_empty());
        }
    }

    #[test]
    fn cohere_korean_learns_a_steady_background_instead_of_reopening_it() {
        let mut s = Speech::default();
        let mut parts = Vec::new();
        let t = Instant::now();
        s.feed_cohere(&vec![0.004; 3 * RATE], t, |c| parts.push(c));
        assert!(parts.len() <= 1);
        s.feed_cohere(&vec![0.004; 16 * RATE], t, |_| {
            panic!("reopened steady background")
        });
        s.feed_cohere(&[0.03; FRAME * 15], t, |_| unreachable!());
        let end = s.finish().unwrap();
        assert!(end.pcm.len() <= FRAME * 15 + LEAD);
    }

    #[test]
    fn cohere_korean_does_not_split_a_weaker_ending_on_room_noise() {
        let now = Instant::now();
        let mut s = Speech::default();
        let mut clips = Vec::new();
        s.feed_cohere(&vec![0.04; RATE * 6], now, |c| clips.push(c));
        s.feed_cohere(&[0.007; FRAME * 16], now, |c| clips.push(c));
        s.feed_cohere(&[0.04; FRAME * 18], now, |c| clips.push(c));
        assert!(clips.is_empty(), "low syllables are not a pause");
        assert_eq!(s.finish().unwrap().pcm.len(), RATE * 6 + FRAME * 34);
    }

    #[test]
    fn cohere_korean_continuous_speech_preserves_the_eight_second_bound() {
        let mut s = Speech::default();
        let mut parts = Vec::new();
        s.feed_cohere(&vec![0.1; MAX], Instant::now(), |c| parts.push(c));
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].pcm.len(), MAX);
        assert!(parts[0].until_ms.is_some());
    }

    #[test]
    fn sustained_tail_requires_real_voice_after_a_stable_sentence() {
        let mut clip = Utterance {
            pcm: vec![0; RATE * 5],
            last_voice: Instant::now(),
            from_ms: 0,
            until_ms: None,
        };
        let end = RATE * 2;
        assert!(clip.sustained_tail(end).is_none());
        clip.pcm[end..end + RATE / 4].fill(4000);
        assert!(clip.sustained_tail(end).is_none());
        clip.pcm[end..end + RATE * 2].fill(4000);
        let (a, b) = clip.sustained_tail(end).unwrap();
        assert!(a.len() > b.len() && b.len() > RATE * 2);
        assert!(clip.sustained_tail(RATE * 4).is_none());
        clip.from_ms = 400;
        assert!(clip.sustained_tail(end).is_none());
        clip.from_ms = 0;
        clip.until_ms = Some(7500);
        assert!(clip.sustained_tail(end).is_none());
    }

    #[test]
    fn en_ko_silent_end_uses_only_digital_silence_and_never_closes_the_clip() {
        let now = Instant::now();
        let mut speech = Speech::default();
        speech.feed(&vec![0.15; RATE * 2], now, |_| unreachable!());
        speech.feed(&vec![0.; 11 * FRAME], now, |_| unreachable!());
        assert!(speech.silent_end().is_none());
        speech.feed(&[0.; FRAME], now, |_| unreachable!());
        let (prediction, observed) = speech.silent_end().unwrap();
        assert_eq!(observed, RATE * 2 + 12 * FRAME);
        assert!(speech.silent_end().is_none());
        let mut clips = Vec::new();
        speech.feed(&vec![0.; (PAUSE - 12) * FRAME], now, |clip| {
            clips.push(clip)
        });
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].pcm, prediction.pcm);
        assert_eq!(clips[0].last_voice, prediction.last_voice);
        for level in [0.0001, 0.003] {
            speech.feed(&vec![0.14; RATE * 2], now, |_| unreachable!());
            speech.feed(&vec![level; 12 * FRAME], now, |_| unreachable!());
            assert!(speech.silent_end().is_none());
            speech.finish();
        }
    }

    #[test]
    fn speech_closes_after_pause_and_ignores_silence_or_a_click() {
        let mut speech = Speech::default();
        let mut clips = Vec::new();
        let now = Instant::now();
        let silence = [0.001; FRAME * 40];
        speech.feed(&silence, now, |clip| clips.push(clip.pcm));
        speech.feed(&[0.6; FRAME], now, |clip| clips.push(clip.pcm));
        speech.feed(&silence, now, |clip| clips.push(clip.pcm));
        assert!(clips.is_empty());
        let voice = [0.1; FRAME * 10];
        for part in voice.chunks(177) {
            speech.feed(part, now, |clip| clips.push(clip.pcm));
        }
        assert!(clips.is_empty());
        speech.feed(&silence, now, |clip| clips.push(clip.pcm));
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].len(), LEAD + voice.len() + PAUSE * FRAME);
    }

    #[test]
    fn sends_quiet_speech_to_the_speech_model() {
        let mut speech = Speech::default();
        let mut clips = Vec::new();
        let now = Instant::now();
        speech.feed(&[0.001; FRAME * 40], now, |_| unreachable!());
        speech.feed(&[0.003; FRAME * 20], now, |_| unreachable!());
        speech.feed(&[0.001; FRAME * PAUSE], now, |clip| clips.push(clip));
        assert_eq!(clips.len(), 1);
    }

    #[test]
    fn keeps_the_noise_floor_when_an_utterance_finishes() {
        let mut speech = Speech::default();
        let mut clips = Vec::new();
        let now = Instant::now();
        let background = vec![0.004; RATE * 3];
        speech.feed(&background, now, |clip| clips.push(clip));
        assert_eq!(clips.len(), 1);
        speech.feed(&background, now, |_| {
            panic!("steady noise reopened the utterance")
        });
        speech.feed(&[0.015; FRAME * 12], now, |_| unreachable!());
        speech.feed(&background, now, |clip| clips.push(clip));
        assert_eq!(clips.len(), 2);
        assert!(speech.finish().is_none());
    }

    #[test]
    fn a_brief_soft_lead_in_keeps_the_normal_speech_boundary() {
        let mut speech = Speech::default();
        let now = Instant::now();
        speech.feed(&[0.003; FRAME * 3], now, |_| unreachable!());
        speech.feed(&[0.0; LEAD], now, |_| unreachable!());
        speech.feed(&[0.1; FRAME * 10], now, |_| unreachable!());
        let clip = speech.finish().unwrap();
        assert_eq!(clip.pcm.len(), LEAD + FRAME * 10);
        assert!(clip.pcm[..LEAD].iter().all(|&sample| sample == 0));
    }

    #[test]
    fn preview_keeps_audio_until_a_real_pause() {
        let mut speech = Speech::default();
        let mut clips = Vec::new();
        let now = Instant::now();
        speech.feed(&vec![0.1; RATE * 2], now, |clip| clips.push(clip));
        assert_eq!(speech.preview().unwrap().pcm.len(), 2 * RATE);
        assert!(speech.preview().is_none());
        speech.feed(&[0.0; 8 * FRAME], now, |clip| clips.push(clip));
        speech.feed(&vec![0.1; RATE * 3], now, |clip| clips.push(clip));
        assert!(clips.is_empty());
        speech.feed(&[0.0; PAUSE * FRAME], now, |clip| clips.push(clip));
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].pcm.len(), 5 * RATE + (8 + PAUSE) * FRAME);
        assert!(speech.preview().is_none());
    }

    #[test]
    fn long_speech_keeps_audio_on_both_sides_of_the_window_boundary() {
        let mut speech = Speech::default();
        let mut clips = Vec::new();
        let now = Instant::now();
        speech.feed(&vec![0.1; MAX + RATE], now, |clip| clips.push(clip));
        let left = &clips[0];
        let right = speech.finish().unwrap();
        assert_eq!(clips.len(), 1);
        assert_eq!((left.pcm.len(), left.until_ms), (MAX, Some(7500)));
        assert_eq!(
            (&left.pcm[MAX - OVERLAP..], right.from_ms),
            (&right.pcm[..OVERLAP], 400)
        );
        assert_eq!(right.pcm.len(), OVERLAP + RATE);
        assert_eq!(left.owned_first_window().unwrap().len(), 7500 * 16);
        assert!(right.owned_first_window().is_none());
        assert!(Utterance {
            from_ms: 400,
            until_ms: Some(7500),
            pcm: vec![0; MAX],
            last_voice: now
        }
        .owned_first_window()
        .is_none());
    }
    #[test]
    fn trailing_pause_avoids_another_decode_and_resuming_keeps_audio() {
        let mut s = Speech::default();
        let now = Instant::now();
        s.feed(&vec![0.1; RATE], now, |_| panic!());
        s.feed(&[0.; FRAME * 10], now, |_| panic!());
        assert!(s.preview().is_none(), "silent tail ran another preview");
        s.feed(&[0.1; FRAME], now, |_| panic!());
        assert_eq!(s.preview().unwrap().pcm.len(), RATE + FRAME * 11);
        assert_eq!(s.finish().unwrap().pcm.len(), RATE + FRAME * 11);
    }
    #[test]
    fn rollover_reserves_the_last_half_second_for_final_work() {
        let mut s = Speech::default();
        let mut clips = vec![];
        let mut ticks = vec![];
        for i in 1..=MAX / FRAME {
            s.feed(&[0.1; FRAME], Instant::now(), |clip| clips.push(clip));
            if s.preview().is_some() {
                ticks.push(i * 20);
            }
        }
        assert_eq!(ticks[0], 1200);
        assert!(ticks.iter().all(|ms| *ms < 7500), "{ticks:?}");
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].pcm.len(), MAX);
        assert_eq!(clips[0].until_ms, Some(7500));
    }
}
