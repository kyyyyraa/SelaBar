//! Emotion/mood prosody tuning, RBJ biquad smooth EQ, stereo polish, and PCM WAV codec.

use std::f64::consts::PI;

const Q_BUTTER: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// High-level expressive delivery mood inferred from utterance text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceMood {
    Neutral,
    Cheerful,
    Sad,
}

/// SSML prosody parameters tailored for Edge Neural TTS and Windows WinRT SSML.
#[derive(Debug, Clone, Copy)]
pub struct MoodProsody {
    pub edge_rate: &'static str,
    pub edge_pitch: &'static str,
    pub winrt_rate: &'static str,
    pub winrt_pitch: &'static str,
}

/// Returns tuned prosody parameters for the given expressive mood.
pub fn prosody_for_mood(mood: VoiceMood) -> MoodProsody {
    match mood {
        VoiceMood::Cheerful => MoodProsody {
            edge_rate: "+8%",
            edge_pitch: "+6Hz",
            winrt_rate: "+8%",
            winrt_pitch: "+5%",
        },
        VoiceMood::Sad => MoodProsody {
            edge_rate: "-11%",
            edge_pitch: "-5Hz",
            winrt_rate: "-10%",
            winrt_pitch: "-5%",
        },
        VoiceMood::Neutral => MoodProsody {
            edge_rate: "+4%",
            edge_pitch: "+2Hz",
            winrt_rate: "+4%",
            winrt_pitch: "+0%",
        },
    }
}

fn contains_word_cue(lower: &str, cue: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = lower[start..].find(cue) {
        let abs_start = start + pos;
        let abs_end = abs_start + cue.len();
        let before_ok = lower[..abs_start]
            .chars()
            .next_back()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        let after_ok = lower[abs_end..]
            .chars()
            .next()
            .map(|c| !c.is_alphanumeric())
            .unwrap_or(true);
        if before_ok && after_ok {
            return true;
        }
        start = abs_start + cue.chars().next().map(|c| c.len_utf8()).unwrap_or(1);
    }
    false
}

/// Detects whether raw utterance text calls for a `Cheerful`, `Sad`, or `Neutral` delivery.
/// Inspects raw text before sanitization so punctuation (`!`, `...`) and emojis contribute.
pub fn detect_voice_mood(raw_text: &str) -> VoiceMood {
    let lower = raw_text.to_lowercase();
    let mut cheerful_score: i32 = 0;
    let mut sad_score: i32 = 0;

    const CHEERFUL_STRONG_WORDS: &[&str] = &[
        "yeay",
        "hore",
        "mantap",
        "keren",
        "berhasil",
        "selesai",
        "sukses",
        "selamat",
        "bagus",
        "hebat",
        "asyik",
        "asik",
        "wih",
        "wah",
        "cerah",
        "terima kasih",
        "makasih",
        "senang",
        "semangat",
        "siap membantu",
        "lancar",
        "awesome",
        "great",
    ];
    const CHEERFUL_STRONG_SYMBOLS: &[&str] = &["🎉", "😊", "😄", "✨", "🔥"];
    const CHEERFUL_MILD_WORDS: &[&str] = &["halo", "hai", "pagi", "siap", "oke", "aman"];

    const SAD_STRONG_WORDS: &[&str] = &[
        "maaf",
        "mohon maaf",
        "gagal",
        "error",
        "terputus",
        "offline",
        "tidak ditemukan",
        "nggak ketemu",
        "gak ketemu",
        "tidak bisa",
        "belum bisa",
        "nggak bisa",
        "gak bisa",
        "dibatalkan",
        "ditolak",
        "sedih",
        "berat",
        "capek",
        "lelah",
        "istirahat",
        "sayang sekali",
        "sayangnya",
        "rusak",
        "habis",
        "kehabisan",
        "sorry",
        "failed",
    ];
    const SAD_STRONG_SYMBOLS: &[&str] = &["😢", "😔", "😞", "💔"];
    const SAD_MILD_WORDS: &[&str] = &[
        "yah",
        "hemm",
        "hmm",
        "kosong",
        "batal",
        "tenang",
        "sabar",
        "peringatan",
    ];

    for kw in CHEERFUL_STRONG_WORDS {
        if contains_word_cue(&lower, kw) {
            cheerful_score += 2;
        }
    }
    for sym in CHEERFUL_STRONG_SYMBOLS {
        if raw_text.contains(sym) {
            cheerful_score += 2;
        }
    }
    let excl_count = raw_text.chars().filter(|&c| c == '!').count().min(2) as i32;
    cheerful_score += excl_count;
    for kw in CHEERFUL_MILD_WORDS {
        if contains_word_cue(&lower, kw) {
            cheerful_score += 1;
        }
    }

    for kw in SAD_STRONG_WORDS {
        if contains_word_cue(&lower, kw) {
            sad_score += 2;
        }
    }
    for sym in SAD_STRONG_SYMBOLS {
        if raw_text.contains(sym) {
            sad_score += 2;
        }
    }
    if raw_text.contains("...") || raw_text.contains('…') {
        sad_score += 1;
    }
    for kw in SAD_MILD_WORDS {
        if contains_word_cue(&lower, kw) {
            sad_score += 1;
        }
    }

    if sad_score >= 2 && sad_score > cheerful_score {
        VoiceMood::Sad
    } else if cheerful_score >= 2 && cheerful_score > sad_score {
        VoiceMood::Cheerful
    } else {
        VoiceMood::Neutral
    }
}

/// Second-order IIR biquad filter implemented in Direct Form II Transposed.
#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}

impl Biquad {
    fn from_raw(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        let inv_a0 = 1.0 / a0;
        Self {
            b0: b0 * inv_a0,
            b1: b1 * inv_a0,
            b2: b2 * inv_a0,
            a1: a1 * inv_a0,
            a2: a2 * inv_a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    pub fn highpass(sr: f64, f0: f64, q: f64) -> Self {
        let freq = f0.clamp(20.0, 0.44 * sr);
        let w0 = 2.0 * PI * freq / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q.max(0.1));
        let b0 = (1.0 + cos_w0) * 0.5;
        let b1 = -(1.0 + cos_w0);
        let b2 = (1.0 + cos_w0) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    pub fn lowpass(sr: f64, f0: f64, q: f64) -> Self {
        let freq = f0.clamp(20.0, 0.44 * sr);
        let w0 = 2.0 * PI * freq / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q.max(0.1));
        let b0 = (1.0 - cos_w0) * 0.5;
        let b1 = 1.0 - cos_w0;
        let b2 = (1.0 - cos_w0) * 0.5;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    pub fn peaking(sr: f64, f0: f64, q: f64, gain_db: f64) -> Self {
        let freq = f0.clamp(20.0, 0.44 * sr);
        let w0 = 2.0 * PI * freq / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let a = 10.0_f64.powf(gain_db / 40.0);
        let alpha = sin_w0 / (2.0 * q.max(0.1));
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    pub fn process_in_place(&mut self, samples: &mut [f64]) {
        for x in samples.iter_mut() {
            let inp = *x;
            let out = self.b0 * inp + self.z1;
            self.z1 = self.b1 * inp - self.a1 * out + self.z2;
            self.z2 = self.b2 * inp - self.a2 * out;
            *x = out;
        }
    }
}

fn fft_256_in_place(buf: &mut [(f64, f64); 256], inverse: bool) {
    for i in 0..256usize {
        let j = (i as u8).reverse_bits() as usize;
        if i < j {
            buf.swap(i, j);
        }
    }
    let dir = if inverse { 1.0 } else { -1.0 };
    let mut len = 2usize;
    while len <= 256 {
        let half = len / 2;
        let ang = dir * 2.0 * PI / len as f64;
        let (wlen_re, wlen_im) = (ang.cos(), ang.sin());
        let mut start = 0usize;
        while start < 256 {
            let (mut w_re, mut w_im) = (1.0, 0.0);
            for k in 0..half {
                let (u_re, u_im) = buf[start + k];
                let (t_re, t_im) = buf[start + k + half];
                let v_re = t_re * w_re - t_im * w_im;
                let v_im = t_re * w_im + t_im * w_re;
                buf[start + k] = (u_re + v_re, u_im + v_im);
                buf[start + k + half] = (u_re - v_re, u_im - v_im);
                let nw_re = w_re * wlen_re - w_im * wlen_im;
                let nw_im = w_re * wlen_im + w_im * wlen_re;
                w_re = nw_re;
                w_im = nw_im;
            }
            start += len;
        }
        len *= 2;
    }
    if inverse {
        let inv_n = 1.0 / 256.0;
        for c in buf.iter_mut() {
            c.0 *= inv_n;
            c.1 *= inv_n;
        }
    }
}

/// Suppresses stationary low-frequency cooling-pad / fan noise on 16 kHz mono mic audio
/// using a Butterworth high-pass filter followed by 256-pt STFT Wiener spectral gating.
pub fn denoise_speech_16k(
    samples: &[f32],
    mode: crate::voice::vad::NoiseSuppressionMode,
) -> Vec<f32> {
    use crate::voice::vad::NoiseSuppressionMode;

    if mode == NoiseSuppressionMode::Off || samples.len() < 256 {
        return samples.to_vec();
    }

    let (hp_freq, alpha, gain_floor) = match mode {
        NoiseSuppressionMode::Strong => (180.0, 2.4_f64, 0.08_f64),
        NoiseSuppressionMode::Auto => (130.0, 1.6_f64, 0.14_f64),
        NoiseSuppressionMode::Off => unreachable!(),
    };

    let mut work: Vec<f64> = samples.iter().map(|&s| s as f64).collect();
    Biquad::highpass(16000.0, hp_freq, Q_BUTTER).process_in_place(&mut work);

    const N: usize = 256;
    const HOP: usize = 128;
    const BINS: usize = N / 2 + 1;

    let mut win = [0.0_f64; N];
    for (i, w) in win.iter_mut().enumerate() {
        let hann = 0.5 * (1.0 - (2.0 * PI * i as f64 / N as f64).cos());
        *w = hann.sqrt();
    }

    let n_frames = (work.len() / HOP) + 1;
    let mut specs: Vec<[(f64, f64); N]> = Vec::with_capacity(n_frames);
    let mut powers: Vec<(usize, f64, [f64; BINS])> = Vec::with_capacity(n_frames);

    for f_idx in 0..n_frames {
        let start = f_idx * HOP;
        let mut buf = [(0.0_f64, 0.0_f64); N];
        for i in 0..N {
            let s = work.get(start + i).copied().unwrap_or(0.0);
            buf[i] = (s * win[i], 0.0);
        }
        fft_256_in_place(&mut buf, false);
        let mut psd = [0.0_f64; BINS];
        let mut total_e = 0.0_f64;
        for (k, c) in buf.iter().take(BINS).enumerate() {
            let p = c.0 * c.0 + c.1 * c.1;
            psd[k] = p;
            total_e += p;
        }
        powers.push((f_idx, total_e, psd));
        specs.push(buf);
    }

    // Estimate stationary fan noise PSD from the quietest 25% of frames
    let mut by_energy: Vec<(usize, f64)> = powers.iter().map(|(i, e, _)| (*i, *e)).collect();
    by_energy.sort_by(|a, b| a.1.total_cmp(&b.1));
    let noise_count = (by_energy.len() / 4).max(1);
    let mut noise_psd = [0.0_f64; BINS];
    for &(idx, _) in by_energy.iter().take(noise_count) {
        let (_, _, ref psd) = powers[idx];
        for k in 0..BINS {
            noise_psd[k] += psd[k];
        }
    }
    let inv_nc = 1.0 / noise_count as f64;
    for np in &mut noise_psd {
        *np *= inv_nc;
    }

    let mut out = vec![0.0_f64; work.len() + N];
    let mut norm_acc = vec![0.0_f64; work.len() + N];
    let mut prev_gain = [1.0_f64; BINS];

    for (f_idx, mut spec) in specs.into_iter().enumerate() {
        let (_, _, ref psd) = powers[f_idx];
        for k in 0..BINS {
            let p = psd[k].max(1e-12);
            let raw_g = ((p - alpha * noise_psd[k]) / p).clamp(gain_floor, 1.0);
            let g = 0.65 * prev_gain[k] + 0.35 * raw_g;
            prev_gain[k] = g;
            spec[k].0 *= g;
            spec[k].1 *= g;
            if k > 0 && k < N / 2 {
                spec[N - k] = (spec[k].0, -spec[k].1);
            }
        }
        spec[0].1 = 0.0;
        spec[N / 2].1 = 0.0;

        fft_256_in_place(&mut spec, true);
        let start = f_idx * HOP;
        for i in 0..N {
            let w = win[i];
            out[start + i] += spec[i].0 * w;
            norm_acc[start + i] += w * w;
        }
    }

    work.iter()
        .enumerate()
        .map(|(i, _)| {
            let d = norm_acc[i];
            let v = if d > 1e-4 { out[i] / d } else { out[i] };
            (v as f32).clamp(-1.0, 1.0)
        })
        .collect()
}

/// Applies silence trimming, mood-matched smooth EQ, gentle soft-clipping, and subtle Haas stereo
/// width to a mono `f64` stream, encoding the result into a 16-bit stereo RIFF PCM WAV buffer.
pub fn polish_mono_to_stereo_wav(samples: &[f64], sample_rate: u32, mood: VoiceMood) -> Vec<u8> {
    if samples.is_empty() || sample_rate == 0 {
        return Vec::new();
    }

    let sr = sample_rate as f64;
    let nyquist_guard = 0.44 * sr;
    let silence_thresh = 0.0056; // ~ -45 dB

    // Trim leading/trailing silence while keeping natural attack/decay margins
    let first_non_silent = samples.iter().position(|&s| s.abs() >= silence_thresh);
    let last_non_silent = samples.iter().rposition(|&s| s.abs() >= silence_thresh);
    let mut y: Vec<f64> = match (first_non_silent, last_non_silent) {
        (Some(start), Some(end)) if start <= end => {
            let lead_pad = (0.02 * sr).round() as usize;
            let tail_pad = (0.04 * sr).round() as usize;
            let s_idx = start.saturating_sub(lead_pad);
            let e_idx = (end + 1 + tail_pad).min(samples.len());
            samples[s_idx..e_idx].to_vec()
        }
        _ => samples.to_vec(),
    };

    if y.is_empty() {
        return Vec::new();
    }

    // 1. Clean low-end rumble (85 Hz HPF)
    Biquad::highpass(sr, 85.0, Q_BUTTER).process_in_place(&mut y);

    // 2. Mood-matched tone shaping
    match mood {
        VoiceMood::Cheerful => {
            if 3200.0 < nyquist_guard {
                Biquad::peaking(sr, 3200.0, 1.2, 2.0).process_in_place(&mut y);
            }
            if 6200.0 < nyquist_guard {
                Biquad::peaking(sr, 6200.0, 1.3, 1.2).process_in_place(&mut y);
            }
        }
        VoiceMood::Sad => {
            if 240.0 < nyquist_guard {
                Biquad::peaking(sr, 240.0, 1.0, 2.2).process_in_place(&mut y);
            }
            if 6800.0 < nyquist_guard {
                Biquad::lowpass(sr, 6800.0, Q_BUTTER).process_in_place(&mut y);
            }
        }
        VoiceMood::Neutral => {
            if 3000.0 < nyquist_guard {
                Biquad::peaking(sr, 3000.0, 1.2, 1.6).process_in_place(&mut y);
            }
        }
    }

    // 3. Smooth fade-in (25 ms) & fade-out (55 ms)
    let len = y.len();
    let fade_in = ((sr * 0.025).round() as usize).min(len);
    for (i, sample) in y[..fade_in].iter_mut().enumerate() {
        let ramp = if fade_in > 1 {
            i as f64 / (fade_in - 1) as f64
        } else {
            1.0
        };
        *sample *= ramp;
    }
    let fade_out = ((sr * 0.055).round() as usize).min(len);
    let out_start = len - fade_out;
    for (i, sample) in y[out_start..].iter_mut().enumerate() {
        let ramp = if fade_out > 1 {
            1.0 - (i as f64 / (fade_out - 1) as f64)
        } else {
            0.0
        };
        *sample *= ramp;
    }

    // 4. Normalize peak to 0.90, then smooth tanh soft-clipper
    let peak = y
        .iter()
        .fold(0.0_f64, |acc, &s| if s.is_finite() { acc.max(s.abs()) } else { acc });
    let norm = if peak > 1e-6 { 0.90 / peak } else { 1.0 };
    for sample in y.iter_mut() {
        let scaled = if sample.is_finite() { *sample * norm } else { 0.0 };
        *sample = (scaled * 1.06).tanh() * 0.92;
    }

    // 5. Subtle stereo Haas air width + encode 16-bit PCM WAV
    let delay_sec = if mood == VoiceMood::Sad { 0.008 } else { 0.004 };
    let delay = ((sr * delay_sec).round() as usize).min(len);

    let data_bytes = (len * 4) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let byte_rate = sample_rate.saturating_mul(4);

    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&riff_size.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
    wav.extend_from_slice(&2u16.to_le_bytes()); // stereo
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&byte_rate.to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes()); // block_align = 2 ch * 2 bytes
    wav.extend_from_slice(&16u16.to_le_bytes()); // bits_per_sample
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    for i in 0..len {
        let left = y[i];
        let delayed = if i >= delay { y[i - delay] } else { 0.0 };
        let right = 0.88 * left + 0.12 * delayed;

        let l_i16 = (left * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
        let r_i16 = (right * 32767.0).round().clamp(-32767.0, 32767.0) as i16;
        wav.extend_from_slice(&l_i16.to_le_bytes());
        wav.extend_from_slice(&r_i16.to_le_bytes());
    }

    wav
}

/// Decodes an uncompressed 16-bit PCM RIFF WAV buffer into mono `f64` samples in `[-1.0, 1.0]`
/// alongside its sample rate.
pub fn decode_wav_mono_f64(wav: &[u8]) -> Option<(Vec<f64>, u32)> {
    if wav.len() < 44 || &wav[0..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }

    let mut pos = 12usize;
    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut found_fmt = false;
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= wav.len() {
        let chunk_id = &wav[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]) as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start.saturating_add(chunk_size).min(wav.len());

        if chunk_id == b"fmt " && payload_end - payload_start >= 16 {
            let f = &wav[payload_start..payload_end];
            audio_format = u16::from_le_bytes([f[0], f[1]]);
            channels = u16::from_le_bytes([f[2], f[3]]);
            sample_rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            bits_per_sample = u16::from_le_bytes([f[14], f[15]]);
            found_fmt = true;
        } else if chunk_id == b"data" {
            data_slice = Some(&wav[payload_start..payload_end]);
        }

        // RIFF chunks are word-aligned (even byte boundary)
        let advance = 8 + chunk_size + (chunk_size & 1);
        pos = pos.saturating_add(advance);
        if found_fmt && data_slice.is_some() {
            break;
        }
    }

    if !found_fmt || audio_format != 1 || bits_per_sample != 16 || sample_rate < 8000 {
        return None;
    }
    if !(1..=2).contains(&channels) {
        return None;
    }

    let data = data_slice?;
    let frame_bytes = (channels as usize) * 2;
    if data.len() < frame_bytes {
        return None;
    }

    let frame_count = data.len() / frame_bytes;
    let mut mono = Vec::with_capacity(frame_count);
    for frame in data.chunks_exact(frame_bytes) {
        if channels == 1 {
            let s = i16::from_le_bytes([frame[0], frame[1]]) as f64 / 32768.0;
            mono.push(s);
        } else {
            let l = i16::from_le_bytes([frame[0], frame[1]]) as f64 / 32768.0;
            let r = i16::from_le_bytes([frame[2], frame[3]]) as f64 / 32768.0;
            mono.push((l + r) * 0.5);
        }
    }

    Some((mono, sample_rate))
}

#[cfg(test)]
mod tests {
    use super::{
        decode_wav_mono_f64, detect_voice_mood, polish_mono_to_stereo_wav, VoiceMood,
    };
    use std::f64::consts::PI;

    #[test]
    fn mood_detection_distinguishes_cheerful_sad_and_neutral() {
        assert_eq!(
            detect_voice_mood("Yeay! Akhirnya semua tugas selesai dengan mantap!"),
            VoiceMood::Cheerful
        );
        assert_eq!(
            detect_voice_mood("Halo! Suara SelaBar siap membantu hari ini!"),
            VoiceMood::Cheerful
        );
        assert_eq!(
            detect_voice_mood("Maaf ya, koneksi lagi terputus dan prosesnya gagal..."),
            VoiceMood::Sad
        );
        assert_eq!(
            detect_voice_mood("Hemm... kelihatannya hari ini cukup berat, istirahat dulu ya."),
            VoiceMood::Sad
        );
        assert_eq!(
            detect_voice_mood("Saat ini jam 3 sore di Jakarta dengan suhu 29 derajat."),
            VoiceMood::Neutral
        );
        // Ensure short cue substrings inside unrelated words don't cause false positives
        assert_eq!(
            detect_voice_mood("Cek dokumen halaman bawah token ini."),
            VoiceMood::Neutral
        );
    }

    #[test]
    fn polish_and_decode_round_trip_produces_valid_stereo_wav() {
        let sr = 24000u32;
        let n = sr as usize; // 1.0 second test tone
        let mut mono = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / sr as f64;
            mono.push(0.45 * (2.0 * PI * 440.0 * t).sin());
        }

        for mood in [VoiceMood::Neutral, VoiceMood::Cheerful, VoiceMood::Sad] {
            let wav = polish_mono_to_stereo_wav(&mono, sr, mood);
            assert!(wav.len() > 44);
            assert_eq!(&wav[0..4], b"RIFF");
            assert_eq!(&wav[8..12], b"WAVE");
            let byte_rate = u32::from_le_bytes([wav[28], wav[29], wav[30], wav[31]]);
            assert_eq!(byte_rate, sr * 4);

            let (decoded, dec_sr) = decode_wav_mono_f64(&wav).expect("valid PCM WAV");
            assert_eq!(dec_sr, sr);
            assert!(!decoded.is_empty());
            assert!(decoded.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        }
    }

    #[test]
    fn denoise_speech_16k_attenuates_fan_hum_while_preserving_voice() {
        use crate::voice::vad::NoiseSuppressionMode;

        let sr = 16000.0_f32;
        let total = 24000usize; // 1.5s
        let mut audio = Vec::with_capacity(total);
        for i in 0..total {
            let t = i as f32 / sr;
            let fan = 0.09 * (2.0 * std::f32::consts::PI * 90.0 * t).sin()
                + 0.06 * (2.0 * std::f32::consts::PI * 160.0 * t).sin();
            let voice = if (9600..19200).contains(&i) {
                0.22 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    + 0.12 * (2.0 * std::f32::consts::PI * 880.0 * t).sin()
            } else {
                0.0
            };
            audio.push(fan + voice);
        }

        let rms = |slice: &[f32]| -> f32 {
            (slice.iter().map(|s| s * s).sum::<f32>() / slice.len().max(1) as f32).sqrt()
        };

        let raw_fan_rms = rms(&audio[800..8800]);
        let cleaned = super::denoise_speech_16k(&audio, NoiseSuppressionMode::Auto);
        assert_eq!(cleaned.len(), audio.len());

        let clean_fan_rms = rms(&cleaned[800..8800]);
        let clean_voice_rms = rms(&cleaned[10400..18400]);
        let fan_att_db = 20.0 * (raw_fan_rms / clean_fan_rms.max(1e-6)).log10();

        assert!(
            fan_att_db > 10.0,
            "expected >10 dB fan hum attenuation, got {:.2} dB (raw={:.4}, clean={:.4})",
            fan_att_db,
            raw_fan_rms,
            clean_fan_rms
        );
        assert!(
            clean_voice_rms > 0.10,
            "expected voice RMS preserved >0.10, got {:.4}",
            clean_voice_rms
        );
    }
}
