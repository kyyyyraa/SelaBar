use std::f64::consts::PI;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseSuppressionMode {
    Off,
    Auto,
    Strong,
}

impl NoiseSuppressionMode {
    pub fn from_setting(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Self::Off,
            "strong" => Self::Strong,
            _ => Self::Auto,
        }
    }

    pub fn as_u8(self) -> u8 {
        match self {
            Self::Off => 0,
            Self::Auto => 1,
            Self::Strong => 2,
        }
    }

    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Off,
            2 => Self::Strong,
            _ => Self::Auto,
        }
    }
}

pub struct VadConfig {
    pub min_threshold: f32,
    pub min_speech_chunks: u32,
    pub no_speech_timeout: Duration,
    pub silence_duration: Duration,
    pub hard_cap_duration: Duration,
    pub noise_mode: NoiseSuppressionMode,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            min_threshold: 0.006,
            min_speech_chunks: 2,
            no_speech_timeout: Duration::from_secs(6),
            silence_duration: Duration::from_millis(1200),
            hard_cap_duration: Duration::from_secs(30),
            noise_mode: NoiseSuppressionMode::Auto,
        }
    }
}

pub enum VadState {
    Listening,
    Speaking {
        speech_start: Instant,
        last_speech: Instant,
    },
    Finished(VadFinishReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VadFinishReason {
    SilenceTimeout,
    HardCapTimeout,
    NoSpeechTimeout,
}

struct VadBiquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl VadBiquad {
    fn highpass(sr: f64, f0: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * f0 / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        let a0 = 1.0 + alpha;
        let inv_a0 = 1.0 / a0;
        Self {
            b0: ((1.0 + cos_w0) * 0.5) * inv_a0,
            b1: (-(1.0 + cos_w0)) * inv_a0,
            b2: ((1.0 + cos_w0) * 0.5) * inv_a0,
            a1: (-2.0 * cos_w0) * inv_a0,
            a2: (1.0 - alpha) * inv_a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn lowpass(sr: f64, f0: f64, q: f64) -> Self {
        let w0 = 2.0 * PI * f0 / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q);
        let a0 = 1.0 + alpha;
        let inv_a0 = 1.0 / a0;
        Self {
            b0: ((1.0 - cos_w0) * 0.5) * inv_a0,
            b1: (1.0 - cos_w0) * inv_a0,
            b2: ((1.0 - cos_w0) * 0.5) * inv_a0,
            a1: (-2.0 * cos_w0) * inv_a0,
            a2: (1.0 - alpha) * inv_a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn step(&mut self, inp: f64) -> f64 {
        let out = self.b0 * inp + self.z1;
        self.z1 = self.b1 * inp - self.a1 * out + self.z2;
        self.z2 = self.b2 * inp - self.a2 * out;
        out
    }
}

pub struct VoiceActivityDetector {
    config: VadConfig,
    noise_floor: f32,
    first_frame: bool,
    speech_streak: u32,
    speech_peak: f32,
    calibration_until: Instant,
    state: VadState,
    start_time: Instant,
    bp_hp: VadBiquad,
    bp_lp: VadBiquad,
}

impl VoiceActivityDetector {
    pub fn new(config: VadConfig) -> Self {
        let now = Instant::now();
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let hp_freq = match config.noise_mode {
            NoiseSuppressionMode::Strong => 240.0,
            _ => 180.0,
        };
        Self {
            noise_floor: config.min_threshold,
            first_frame: true,
            speech_streak: 0,
            speech_peak: 0.0,
            calibration_until: now + Duration::from_millis(300),
            config,
            state: VadState::Listening,
            start_time: now,
            bp_hp: VadBiquad::highpass(16000.0, hp_freq, q),
            bp_lp: VadBiquad::lowpass(16000.0, 3800.0, q),
        }
    }

    pub fn calculate_rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
        (sum_sq / samples.len() as f32).sqrt()
    }

    fn bandpass_rms(&mut self, samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let mut sum_sq = 0.0_f64;
        for &s in samples {
            let hp = self.bp_hp.step(s as f64);
            let bp = self.bp_lp.step(hp);
            sum_sq += bp * bp;
        }
        (sum_sq / samples.len() as f64).sqrt() as f32
    }

    pub fn process_chunk(&mut self, samples: &[f32]) -> (f32, bool, Option<VadFinishReason>) {
        self.process_chunk_at(samples, Instant::now())
    }

    fn process_chunk_at(
        &mut self,
        samples: &[f32],
        now: Instant,
    ) -> (f32, bool, Option<VadFinishReason>) {
        let mode = self.config.noise_mode;
        let rms = if mode == NoiseSuppressionMode::Off {
            Self::calculate_rms(samples)
        } else {
            self.bandpass_rms(samples)
        };
        let in_calibration =
            matches!(self.state, VadState::Listening) && now < self.calibration_until;
        let max_floor = if mode == NoiseSuppressionMode::Off {
            0.08
        } else {
            0.15
        };

        if matches!(self.state, VadState::Listening) {
            if self.first_frame {
                self.first_frame = false;
                self.noise_floor = rms.clamp(0.003, max_floor);
            } else if in_calibration {
                self.noise_floor =
                    (self.noise_floor + (rms - self.noise_floor) * 0.25).clamp(0.003, max_floor);
            } else if rms < self.noise_floor {
                self.noise_floor =
                    (self.noise_floor + (rms - self.noise_floor) * 0.08).max(0.003);
            } else if mode != NoiseSuppressionMode::Off && rms < self.noise_floor * 1.8 {
                let up_rate = if mode == NoiseSuppressionMode::Strong {
                    0.10
                } else {
                    0.06
                };
                self.noise_floor =
                    (self.noise_floor + (rms - self.noise_floor) * up_rate).min(max_floor);
            } else {
                self.noise_floor =
                    (self.noise_floor + (rms - self.noise_floor) * 0.02).min(max_floor);
            }
        }

        if !self.config.hard_cap_duration.is_zero()
            && now.duration_since(self.start_time) >= self.config.hard_cap_duration
        {
            self.state = VadState::Finished(VadFinishReason::HardCapTimeout);
            return (rms, false, Some(VadFinishReason::HardCapTimeout));
        }

        let (start_mult, start_floor_mult, stop_mult, stop_floor_mult, peak_mult, peak_decay, extra_chunks) =
            match mode {
                NoiseSuppressionMode::Off => (2.6, 1.0, 1.9, 0.85, 0.16, 0.985, 0),
                NoiseSuppressionMode::Auto => (2.9, 1.0, 2.2, 1.0, 0.22, 0.97, 0),
                NoiseSuppressionMode::Strong => (3.4, 1.25, 2.6, 1.15, 0.26, 0.955, 1),
            };
        let req_chunks = self.config.min_speech_chunks.max(1) + extra_chunks;

        match self.state {
            VadState::Listening => {
                let start_thresh =
                    (self.noise_floor * start_mult).max(self.config.min_threshold * start_floor_mult);
                let is_speech_start = rms > start_thresh;
                if !in_calibration && is_speech_start {
                    self.speech_streak += 1;
                    if self.speech_streak >= req_chunks {
                        self.speech_peak = rms;
                        self.state = VadState::Speaking {
                            speech_start: now,
                            last_speech: now,
                        };
                        return (rms, true, None);
                    }
                    (rms, false, None)
                } else {
                    self.speech_streak = 0;
                    if now.duration_since(self.start_time) >= self.config.no_speech_timeout {
                        self.state = VadState::Finished(VadFinishReason::NoSpeechTimeout);
                        (rms, false, Some(VadFinishReason::NoSpeechTimeout))
                    } else {
                        (rms, false, None)
                    }
                }
            }
            VadState::Speaking {
                speech_start,
                mut last_speech,
            } => {
                self.speech_peak = (self.speech_peak * peak_decay).max(rms);
                let stop_thresh = (self.noise_floor * stop_mult)
                    .max(self.config.min_threshold * stop_floor_mult)
                    .max(self.speech_peak * peak_mult);
                let is_speech_sample = rms > stop_thresh;
                if is_speech_sample {
                    last_speech = now;
                    self.state = VadState::Speaking {
                        speech_start,
                        last_speech,
                    };
                    (rms, true, None)
                } else if now.duration_since(last_speech) >= self.config.silence_duration {
                    self.state = VadState::Finished(VadFinishReason::SilenceTimeout);
                    (rms, false, Some(VadFinishReason::SilenceTimeout))
                } else {
                    self.state = VadState::Speaking {
                        speech_start,
                        last_speech,
                    };
                    (rms, true, None)
                }
            }
            VadState::Finished(reason) => (rms, false, Some(reason)),
        }
    }
}

pub fn trim_silence(audio: &[f32], sample_rate: usize) -> Vec<f32> {
    if audio.is_empty() {
        return Vec::new();
    }
    let peak = audio.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    let threshold = (peak * 0.08).max(0.0015);
    let mut i = 0;
    while i < audio.len() && audio[i].abs() < threshold {
        i += 1;
    }
    let mut j = audio.len().saturating_sub(1);
    while j > i && audio[j].abs() < threshold {
        j -= 1;
    }
    if j <= i {
        return audio.to_vec();
    }
    let pad = (sample_rate as f32 * 0.15) as usize;
    let from = i.saturating_sub(pad);
    let to = (j + 1 + pad).min(audio.len());
    audio[from..to].to_vec()
}

pub fn normalize_audio(audio: &[f32], target_peak: f32) -> (Vec<f32>, f32) {
    let peak = audio.iter().map(|s| s.abs()).fold(0.0_f32, f32::max);
    if peak < 1e-6 {
        return (audio.to_vec(), peak);
    }
    let gain = (target_peak / peak).min(60.0);
    let out = audio.iter().map(|s| (s * gain).clamp(-1.0, 1.0)).collect();
    (out, peak)
}

/// Recommended end-of-speech silence window (ms) for Live Voice / command turns.
pub fn recommended_command_silence_ms(noise_mode: NoiseSuppressionMode) -> u64 {
    match noise_mode {
        NoiseSuppressionMode::Strong => 750,
        NoiseSuppressionMode::Auto => 850,
        NoiseSuppressionMode::Off => 1200,
    }
}

/// Lightweight energy-based barge-in detector used while TTS audio is playing.
/// Requires sustained energy above `threshold` for `sustained_ms`, allowing a brief
/// single-chunk dip so natural speech cadence triggers reliably without echo spikes.
#[derive(Debug, Clone)]
pub struct BargeInMonitor {
    threshold: f32,
    sustained_ms: u64,
    accumulated_ms: f32,
    dip_allowance: u8,
    triggered: bool,
}

impl BargeInMonitor {
    pub fn new(threshold: f32, sustained_ms: u64) -> Self {
        Self {
            threshold: threshold.max(0.0),
            sustained_ms,
            accumulated_ms: 0.0,
            dip_allowance: 0,
            triggered: false,
        }
    }

    pub fn default_tts() -> Self {
        // High enough to reject normal laptop speaker bleed during TTS playback,
        // while still catching deliberate close-mic human speech interruption.
        Self::new(0.125, 260)
    }

    pub fn reset(&mut self) {
        self.accumulated_ms = 0.0;
        self.dip_allowance = 0;
        self.triggered = false;
    }

    /// Feeds one mono PCM chunk at `sample_rate` Hz.
    /// Returns `true` once per speech burst when energy stays >= `threshold`
    /// continuously for >= `sustained_ms` (allowing a single brief dip chunk).
    pub fn feed_chunk(&mut self, samples: &[f32], sample_rate: u32) -> bool {
        if samples.is_empty() || sample_rate == 0 {
            return false;
        }
        let rms = VoiceActivityDetector::calculate_rms(samples);
        let chunk_ms = (samples.len() as f32 * 1000.0) / sample_rate as f32;

        if rms >= self.threshold {
            self.dip_allowance = 1;
            self.accumulated_ms += chunk_ms;
            if !self.triggered && self.accumulated_ms >= self.sustained_ms as f32 {
                self.triggered = true;
                return true;
            }
            false
        } else if self.accumulated_ms > 0.0 && self.dip_allowance > 0 {
            self.dip_allowance -= 1;
            false
        } else {
            self.accumulated_ms = 0.0;
            self.dip_allowance = 0;
            self.triggered = false;
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambient_noise_calibrates_without_false_trigger_then_speech_triggers_and_stops() {
        let mut vad = VoiceActivityDetector::new(VadConfig {
            min_threshold: 0.0015,
            min_speech_chunks: 2,
            no_speech_timeout: Duration::from_secs(6),
            silence_duration: Duration::from_millis(600),
            hard_cap_duration: Duration::from_secs(20),
            noise_mode: NoiseSuppressionMode::Off,
        });
        let t0 = vad.start_time;
        let ambient = [0.025_f32; 32];
        for i in 0..8 {
            let t = t0 + Duration::from_millis(i * 60);
            let (_, sp, done) = vad.process_chunk_at(&ambient, t);
            assert!(!sp, "steady ambient noise at {}ms must not trigger speech", i * 60);
            assert!(done.is_none());
        }

        // Single brief transient spike must not trigger due to min_speech_chunks = 2
        let loud = [0.16_f32; 32];
        let (_, sp1, _) = vad.process_chunk_at(&loud, t0 + Duration::from_millis(500));
        assert!(!sp1);
        let (_, _, _) = vad.process_chunk_at(&ambient, t0 + Duration::from_millis(530));

        // Sustained speech (2 consecutive chunks above threshold) triggers Speaking
        let (_, _, _) = vad.process_chunk_at(&loud, t0 + Duration::from_millis(600));
        let (_, sp2, _) = vad.process_chunk_at(&loud, t0 + Duration::from_millis(630));
        assert!(sp2);

        // Returns to ambient -> SilenceTimeout after silence_duration (600ms)
        let (_, _, done_mid) = vad.process_chunk_at(&ambient, t0 + Duration::from_millis(900));
        assert!(done_mid.is_none());
        let (_, _, done_end) = vad.process_chunk_at(&ambient, t0 + Duration::from_millis(1250));
        assert_eq!(done_end, Some(VadFinishReason::SilenceTimeout));
    }

    #[test]
    fn brief_quiet_dip_followed_by_fan_noise_does_not_pin_speaking() {
        let mut vad = VoiceActivityDetector::new(VadConfig {
            min_threshold: 0.006,
            min_speech_chunks: 2,
            no_speech_timeout: Duration::from_secs(6),
            silence_duration: Duration::from_millis(800),
            hard_cap_duration: Duration::from_secs(20),
            noise_mode: NoiseSuppressionMode::Off,
        });
        let t0 = vad.start_time;
        let fan = [0.006_f32; 32];
        let dip = [0.0001_f32; 32];
        let speech = [0.12_f32; 32];

        for i in 0..6 {
            let (_, sp, _) = vad.process_chunk_at(&fan, t0 + Duration::from_millis(i * 60));
            assert!(!sp);
        }
        // Brief near-zero dip after calibration
        let (_, sp_dip, _) = vad.process_chunk_at(&dip, t0 + Duration::from_millis(380));
        assert!(!sp_dip);
        // Back to fan noise: must NOT falsely trigger Speaking
        for i in 0..4 {
            let (_, sp, _) = vad.process_chunk_at(&fan, t0 + Duration::from_millis(420 + i * 30));
            assert!(!sp);
        }
        // Genuine speech starts
        let _ = vad.process_chunk_at(&speech, t0 + Duration::from_millis(600));
        let (_, sp_on, _) = vad.process_chunk_at(&speech, t0 + Duration::from_millis(630));
        assert!(sp_on);

        // User stops speaking back to fan noise -> ends right after 800ms silence_duration
        let (_, _, mid) = vad.process_chunk_at(&fan, t0 + Duration::from_millis(1100));
        assert!(mid.is_none());
        let (_, _, done) = vad.process_chunk_at(&fan, t0 + Duration::from_millis(1450));
        assert_eq!(done, Some(VadFinishReason::SilenceTimeout));
    }

    #[test]
    fn unlimited_duration_never_cuts_off_long_speech_and_respects_silence_timeout() {
        for silence_ms in [1500u64, 3000u64] {
            let mut vad = VoiceActivityDetector::new(VadConfig {
                min_threshold: 0.006,
                min_speech_chunks: 2,
                no_speech_timeout: Duration::from_secs(8),
                silence_duration: Duration::from_millis(silence_ms),
                hard_cap_duration: Duration::ZERO,
                noise_mode: NoiseSuppressionMode::Off,
            });
            let t0 = vad.start_time;
            let quiet = [0.001_f32; 32];
            let speech = [0.15_f32; 32];

            // Calibrate 300ms
            for i in 0..6 {
                let (_, _, done) = vad.process_chunk_at(&quiet, t0 + Duration::from_millis(i * 60));
                assert!(done.is_none());
            }
            // Start speaking
            let _ = vad.process_chunk_at(&speech, t0 + Duration::from_millis(400));
            let (_, sp, done0) = vad.process_chunk_at(&speech, t0 + Duration::from_millis(440));
            assert!(sp);
            assert!(done0.is_none());

            // Continue speaking continuously for 180 seconds (3 minutes) -> must never hit HardCapTimeout
            let mut last_t = t0 + Duration::from_millis(440);
            for sec in 1..=180u64 {
                last_t = t0 + Duration::from_secs(sec) + Duration::from_millis(440);
                let (_, speaking, done) = vad.process_chunk_at(&speech, last_t);
                assert!(speaking);
                assert!(done.is_none(), "unlimited VAD must not stop at {}s", sec);
            }

            // Quiet shorter than silence_ms stays active
            let (_, _, before) =
                vad.process_chunk_at(&quiet, last_t + Duration::from_millis(silence_ms - 100));
            assert!(before.is_none());
            // Quiet >= silence_ms ends cleanly with SilenceTimeout
            let (_, _, after) =
                vad.process_chunk_at(&quiet, last_t + Duration::from_millis(silence_ms + 20));
            assert_eq!(after, Some(VadFinishReason::SilenceTimeout));
        }
    }

    #[test]
    fn cooling_pad_fan_hum_and_drift_never_pins_speaking_and_detects_speech() {
        let mut vad = VoiceActivityDetector::new(VadConfig {
            min_threshold: 0.006,
            min_speech_chunks: 2,
            no_speech_timeout: Duration::from_secs(10),
            silence_duration: Duration::from_millis(900),
            hard_cap_duration: Duration::ZERO,
            noise_mode: NoiseSuppressionMode::Auto,
        });
        let t0 = vad.start_time;
        let sr = 16000.0_f32;
        let mut seed: u32 = 0x1234_5678;
        let mut gen_fan_chunk = |amp: f32, start_idx: usize| -> Vec<f32> {
            (0..480)
                .map(|i| {
                    let t = (start_idx + i) as f32 / sr;
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let white = ((seed >> 16) as f32 / 32768.0) - 1.0;
                    amp * (0.75 * (2.0 * std::f32::consts::PI * 95.0 * t).sin()
                        + 0.40 * (2.0 * std::f32::consts::PI * 170.0 * t).sin()
                        + 0.08 * white)
                })
                .collect()
        };

        // 1. Calibration + steady fan + +25% fan RPM drift must never falsely trigger Speaking
        let mut sample_idx = 0usize;
        for c in 0..45u64 {
            let drift = 1.0 + 0.25 * (c as f32 / 45.0);
            let chunk = gen_fan_chunk(0.045 * drift, sample_idx);
            sample_idx += chunk.len();
            let (_, sp, done) = vad.process_chunk_at(&chunk, t0 + Duration::from_millis(c * 30));
            assert!(!sp, "cooling pad drift at chunk {c} triggered false Speaking");
            assert!(done.is_none());
        }

        // 2. Spoken voice (420 Hz + 840 Hz) on top of cooling pad noise -> triggers Speaking
        let voice_base_t = Duration::from_millis(1400);
        let mut saw_speaking = false;
        for c in 0..10u64 {
            let mut chunk = gen_fan_chunk(0.056, sample_idx);
            for (i, s) in chunk.iter_mut().enumerate() {
                let t = (sample_idx + i) as f32 / sr;
                *s += 0.14 * (2.0 * std::f32::consts::PI * 420.0 * t).sin()
                    + 0.08 * (2.0 * std::f32::consts::PI * 840.0 * t).sin();
            }
            sample_idx += chunk.len();
            let (_, sp, _) = vad.process_chunk_at(&chunk, t0 + voice_base_t + Duration::from_millis(c * 30));
            if sp {
                saw_speaking = true;
            }
        }
        assert!(saw_speaking, "genuine voice over cooling pad noise must trigger Speaking");

        // 3. Return to cooling pad noise -> must hit SilenceTimeout instead of pinning Speaking
        let mut finished = None;
        for c in 1..=60u64 {
            let chunk = gen_fan_chunk(0.056, sample_idx);
            sample_idx += chunk.len();
            let (_, _, done) = vad.process_chunk_at(
                &chunk,
                t0 + voice_base_t + Duration::from_millis(300 + c * 30),
            );
            if done.is_some() {
                finished = done;
                break;
            }
        }
        assert_eq!(finished, Some(VadFinishReason::SilenceTimeout));
    }

    #[test]
    fn recommended_command_silence_ms_matches_snappy_live_defaults() {
        assert_eq!(
            recommended_command_silence_ms(NoiseSuppressionMode::Strong),
            750
        );
        assert_eq!(
            recommended_command_silence_ms(NoiseSuppressionMode::Auto),
            850
        );
        assert_eq!(
            recommended_command_silence_ms(NoiseSuppressionMode::Off),
            1200
        );
    }

    #[test]
    fn barge_in_monitor_rejects_spike_triggers_on_sustained_speech_and_resets() {
        let mut mon = BargeInMonitor::default_tts();
        // 16000 Hz => 480 samples = 30 ms per chunk
        let speaker_echo = [0.08_f32; 480];
        let loud = [0.18_f32; 480];
        let quiet = [0.005_f32; 480];

        // Moderate laptop TTS speaker bleed must NEVER trigger false barge-in
        for _ in 0..12 {
            assert!(!mon.feed_chunk(&speaker_echo, 16000));
        }

        // Short loud spike (< 260 ms) must not trigger
        for _ in 0..4 {
            assert!(!mon.feed_chunk(&loud, 16000));
        }
        // Two quiet chunks reset accumulation completely
        assert!(!mon.feed_chunk(&quiet, 16000));
        assert!(!mon.feed_chunk(&quiet, 16000));

        // Sustained close speech triggers on the 9th chunk (270 ms >= 260 ms)
        let mut fired_at = None;
        for i in 1..=12 {
            if mon.feed_chunk(&loud, 16000) {
                fired_at = Some(i);
            }
        }
        assert_eq!(fired_at, Some(9));

        // Reset clears latched trigger so a new burst can trigger cleanly
        mon.reset();
        for _ in 0..8 {
            assert!(!mon.feed_chunk(&loud, 16000));
        }
        assert!(mon.feed_chunk(&loud, 16000));
    }

    #[test]
    fn barge_in_monitor_allows_single_brief_dip_without_losing_progress() {
        let mut mon = BargeInMonitor::new(0.04, 150);
        // 16000 Hz => 800 samples = 50 ms per chunk
        let loud = [0.08_f32; 800];
        let dip = [0.01_f32; 800];

        assert!(!mon.feed_chunk(&loud, 16000)); // 50 ms
        assert!(!mon.feed_chunk(&loud, 16000)); // 100 ms
        assert!(!mon.feed_chunk(&dip, 16000)); // single allowed dip
        assert!(mon.feed_chunk(&loud, 16000)); // 150 ms => trigger
    }
}
