//! Professional Voice Effects Processor for AndroidMic
//!
//! Implements Space Marine (Warhammer 40k vox filter) with pro audio chain:
//! 1. Pitch Shift (-1 semitone, -50 cents)
//! 2. Double Echo
//! 3. Fat Snare Compressor
//! 4. EQ Home Theater
//! 5. Boomy Kick Compressor
//! 6. EQ Bright and Punchy
//! 7. EQ Possible Bass
//! 8. Mastering Limiter
//! 9. DeEsser Light

use crate::config::VoicePreset;
use std::f32::consts::PI;

/// Biquad filter state for EQ bands
#[derive(Clone, Debug, Default)]
struct BiquadState {
    // Coefficients
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    // State variables (Direct Form II)
    z1: f32,
    z2: f32,
}

impl BiquadState {
    /// Create a peaking EQ filter
    fn peaking(sample_rate: f32, freq: f32, gain_db: f32, q: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let omega = 2.0 * PI * freq / sample_rate;
        let sin_omega = omega.sin();
        let cos_omega = omega.cos();
        let alpha = sin_omega / (2.0 * q);

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_omega;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_omega;
        let a2 = 1.0 - alpha / a;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Create a highpass filter for DeEsser sidechain
    fn highpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let omega = 2.0 * PI * freq / sample_rate;
        let sin_omega = omega.sin();
        let cos_omega = omega.cos();
        let alpha = sin_omega / (2.0 * q);

        let b0 = (1.0 + cos_omega) / 2.0;
        let b1 = -(1.0 + cos_omega);
        let b2 = (1.0 + cos_omega) / 2.0;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_omega;
        let a2 = 1.0 - alpha;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Create a lowpass filter for radio effect
    fn lowpass(sample_rate: f32, freq: f32, q: f32) -> Self {
        let omega = 2.0 * PI * freq / sample_rate;
        let sin_omega = omega.sin();
        let cos_omega = omega.cos();
        let alpha = sin_omega / (2.0 * q);

        let b0 = (1.0 - cos_omega) / 2.0;
        let b1 = 1.0 - cos_omega;
        let b2 = (1.0 - cos_omega) / 2.0;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_omega;
        let a2 = 1.0 - alpha;

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Process one sample through the filter
    fn process(&mut self, input: f32) -> f32 {
        let output = self.b0 * input + self.z1;
        self.z1 = self.b1 * input - self.a1 * output + self.z2;
        self.z2 = self.b2 * input - self.a2 * output;
        output
    }
}

/// Compressor/Limiter state
#[derive(Clone, Debug)]
struct CompressorState {
    threshold_db: f32,
    ratio: f32,
    attack_coeff: f32,
    release_coeff: f32,
    makeup_gain: f32,
    envelope: f32,
}

impl CompressorState {
    fn new(sample_rate: f32, threshold_db: f32, ratio: f32, attack_ms: f32, release_ms: f32, makeup_db: f32) -> Self {
        Self {
            threshold_db,
            ratio,
            attack_coeff: (-1.0 / (attack_ms * sample_rate / 1000.0)).exp(),
            release_coeff: (-1.0 / (release_ms * sample_rate / 1000.0)).exp(),
            makeup_gain: 10.0_f32.powf(makeup_db / 20.0),
            envelope: 0.0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        // Get input level in dB
        let input_abs = input.abs().max(1e-10);
        let input_db = 20.0 * input_abs.log10();

        // Envelope follower
        let coeff = if input_abs > self.envelope {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.envelope = coeff * self.envelope + (1.0 - coeff) * input_abs;

        // Compute gain reduction
        let env_db = 20.0 * self.envelope.max(1e-10).log10();
        let gain_db = if env_db > self.threshold_db {
            self.threshold_db + (env_db - self.threshold_db) / self.ratio - env_db
        } else {
            0.0
        };

        // Apply gain
        let gain = 10.0_f32.powf(gain_db / 20.0) * self.makeup_gain;
        input * gain
    }
}

/// Limiter for mastering
#[derive(Clone, Debug)]
struct LimiterState {
    ceiling: f32,
    release_coeff: f32,
    envelope: f32,
}

impl LimiterState {
    fn new(sample_rate: f32, ceiling_db: f32, release_ms: f32) -> Self {
        Self {
            ceiling: 10.0_f32.powf(ceiling_db / 20.0),
            release_coeff: (-1.0 / (release_ms * sample_rate / 1000.0)).exp(),
            envelope: 1.0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let input_abs = input.abs();

        // Calculate required gain reduction
        let target_gain = if input_abs > self.ceiling {
            self.ceiling / input_abs
        } else {
            1.0
        };

        // Smooth envelope (instant attack, slow release)
        if target_gain < self.envelope {
            self.envelope = target_gain;
        } else {
            self.envelope = self.release_coeff * self.envelope + (1.0 - self.release_coeff) * target_gain;
        }

        input * self.envelope
    }
}

/// DeEsser state
#[derive(Clone, Debug)]
struct DeEsserState {
    detect_filter: BiquadState,
    threshold_db: f32,
    max_reduction_db: f32,
    attack_coeff: f32,
    release_coeff: f32,
    envelope: f32,
}

impl DeEsserState {
    fn new(sample_rate: f32, detect_freq: f32, threshold_db: f32, max_reduction_db: f32, attack_ms: f32, release_ms: f32) -> Self {
        Self {
            detect_filter: BiquadState::highpass(sample_rate, detect_freq, 0.707),
            threshold_db,
            max_reduction_db,
            attack_coeff: (-1.0 / (attack_ms * sample_rate / 1000.0)).exp(),
            release_coeff: (-1.0 / (release_ms * sample_rate / 1000.0)).exp(),
            envelope: 0.0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        // Detect sibilance in high frequencies
        let detected = self.detect_filter.process(input).abs();

        // Envelope follower
        let coeff = if detected > self.envelope {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.envelope = coeff * self.envelope + (1.0 - coeff) * detected;

        // Calculate reduction
        let env_db = 20.0 * self.envelope.max(1e-10).log10();
        let reduction_db = if env_db > self.threshold_db {
            ((env_db - self.threshold_db) * 0.5).min(-self.max_reduction_db)
        } else {
            0.0
        };

        let gain = 10.0_f32.powf(reduction_db / 20.0);
        input * gain
    }
}

/// Comb filter for metallic resonance
#[derive(Clone, Debug)]
struct CombFilter {
    buffer: Vec<f32>,
    idx: usize,
    feedback: f32,
}

impl CombFilter {
    fn new(sample_rate: f32, delay_ms: f32, feedback: f32) -> Self {
        let delay_samples = (delay_ms * sample_rate / 1000.0) as usize;
        Self {
            buffer: vec![0.0; delay_samples.max(1)],
            idx: 0,
            feedback,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let delayed = self.buffer[self.idx];
        let output = input + delayed * self.feedback;
        self.buffer[self.idx] = output;
        self.idx = (self.idx + 1) % self.buffer.len();
        output
    }
}

/// Radio bandpass filter (cuts low and high frequencies)
#[derive(Clone, Debug)]
struct RadioBandpass {
    hp: BiquadState,  // Highpass
    lp: BiquadState,  // Lowpass
}

impl RadioBandpass {
    fn new(sample_rate: f32, low_cut: f32, high_cut: f32) -> Self {
        Self {
            hp: BiquadState::highpass(sample_rate, low_cut, 0.707),
            lp: BiquadState::lowpass(sample_rate, high_cut, 0.707),
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let hp_out = self.hp.process(input);
        self.lp.process(hp_out)
    }
}

/// Complete Space Marine voice processor
pub struct VoiceEffectProcessor {
    sample_rate: f32,

    // Pitch shifter (high precision)
    pitch_ratio: f32,
    pitch_buffer: Vec<f32>,
    pitch_read_pos: f32,
    pitch_write_pos: usize,

    // Double echo
    echo_buffer1: Vec<f32>,
    echo_buffer2: Vec<f32>,
    echo_idx1: usize,
    echo_idx2: usize,
    echo_feedback1: f32,
    echo_feedback2: f32,
    echo_wet: f32,

    // Comb filters for metallic resonance
    comb1: CombFilter,
    comb2: CombFilter,
    comb_mix: f32,

    // Radio bandpass filter
    radio_filter: RadioBandpass,

    // Distortion amount
    distortion: f32,

    // Fat Snare compressor
    comp_fat_snare: CompressorState,

    // Boomy Kick compressor
    comp_boomy_kick: CompressorState,

    // EQ banks
    eq_home_theater: Vec<BiquadState>,
    eq_bright_punchy: Vec<BiquadState>,
    eq_possible_bass: Vec<BiquadState>,

    // Mastering limiter
    limiter: LimiterState,

    // DeEsser
    deesser: DeEsserState,
}

/// Parameters for voice effects (kept for API compatibility)
#[derive(Clone, Debug)]
pub struct VoiceEffectParams {
    pub pitch_shift_semitones: f32,
    pub bandpass_low_freq: f32,
    pub bandpass_high_freq: f32,
    pub distortion_amount: f32,
    pub reverb_room_size: f32,
    pub reverb_wet: f32,
}

impl VoicePreset {
    pub fn get_params(&self) -> Option<VoiceEffectParams> {
        match self {
            VoicePreset::None => None,
            VoicePreset::SpaceMarine => Some(VoiceEffectParams {
                pitch_shift_semitones: -1.5,
                bandpass_low_freq: 200.0,
                bandpass_high_freq: 4000.0,
                distortion_amount: 0.2,
                reverb_room_size: 0.2,
                reverb_wet: 0.3,
            }),
        }
    }
}

impl VoiceEffectProcessor {
    pub fn new(sample_rate: u32, _params: VoiceEffectParams) -> Self {
        let sr = sample_rate as f32;

        // Pitch ratio: -1 semitone, -50 cents = -1.5 semitones total
        // ratio = 2^(-1.5/12) ≈ 0.9170
        let pitch_ratio = 2.0_f32.powf(-1.5 / 12.0);

        // Pitch buffer: 100ms for high quality
        let pitch_buffer_size = (0.1 * sr) as usize;

        // Echo delays: 25ms and 40ms
        let echo_delay1 = (0.025 * sr) as usize;
        let echo_delay2 = (0.040 * sr) as usize;

        // EQ Home Theater - 20 bands (31Hz to 20kHz, half-octave spacing)
        let eq_home_theater = vec![
            BiquadState::peaking(sr, 31.0, 5.0, 2.0),    // Sub bass
            BiquadState::peaking(sr, 45.0, 5.0, 2.0),    // Sub bass
            BiquadState::peaking(sr, 63.0, 4.0, 2.0),    // Bass
            BiquadState::peaking(sr, 90.0, 4.0, 2.0),    // Bass
            BiquadState::peaking(sr, 125.0, 3.0, 2.0),   // Bass
            BiquadState::peaking(sr, 180.0, 2.0, 2.0),   // Low mid
            BiquadState::peaking(sr, 250.0, 1.0, 2.0),   // Low mid
            BiquadState::peaking(sr, 355.0, 0.0, 2.0),   // Mid
            BiquadState::peaking(sr, 500.0, -1.0, 2.0),  // Mid
            BiquadState::peaking(sr, 710.0, -1.0, 2.0),  // Mid
            BiquadState::peaking(sr, 1000.0, 0.0, 2.0),  // Mid
            BiquadState::peaking(sr, 1400.0, 1.0, 2.0),  // Upper mid
            BiquadState::peaking(sr, 2000.0, 2.0, 2.0),  // Upper mid
            BiquadState::peaking(sr, 2800.0, 3.0, 2.0),  // Presence
            BiquadState::peaking(sr, 4000.0, 3.0, 2.0),  // Presence
            BiquadState::peaking(sr, 5600.0, 2.0, 2.0),  // Brilliance
            BiquadState::peaking(sr, 8000.0, 1.0, 2.0),  // Brilliance
            BiquadState::peaking(sr, 11200.0, 1.0, 2.0), // Air
            BiquadState::peaking(sr, 16000.0, 0.0, 2.0), // Air
            BiquadState::peaking(sr, 20000.0, 0.0, 2.0), // Air
        ];

        // EQ Bright and Punchy - 20 bands focus on presence (2-5kHz boost)
        let eq_bright_punchy = vec![
            BiquadState::peaking(sr, 31.0, 0.0, 2.0),    // Sub bass
            BiquadState::peaking(sr, 45.0, 0.0, 2.0),    // Sub bass
            BiquadState::peaking(sr, 63.0, 0.0, 2.0),    // Bass
            BiquadState::peaking(sr, 90.0, 0.0, 2.0),    // Bass
            BiquadState::peaking(sr, 125.0, 0.0, 2.0),   // Bass
            BiquadState::peaking(sr, 180.0, 0.0, 2.0),   // Low mid
            BiquadState::peaking(sr, 250.0, 0.0, 2.0),   // Low mid
            BiquadState::peaking(sr, 355.0, 1.0, 2.0),   // Mid
            BiquadState::peaking(sr, 500.0, 1.0, 2.0),   // Mid
            BiquadState::peaking(sr, 710.0, 2.0, 2.0),   // Mid
            BiquadState::peaking(sr, 1000.0, 2.0, 2.0),  // Mid
            BiquadState::peaking(sr, 1400.0, 3.0, 2.0),  // Upper mid
            BiquadState::peaking(sr, 2000.0, 4.0, 2.0),  // Upper mid - PUNCH
            BiquadState::peaking(sr, 2800.0, 5.0, 2.0),  // Presence - PUNCH
            BiquadState::peaking(sr, 4000.0, 5.0, 2.0),  // Presence - PUNCH
            BiquadState::peaking(sr, 5600.0, 4.0, 2.0),  // Brilliance
            BiquadState::peaking(sr, 8000.0, 3.0, 2.0),  // Brilliance
            BiquadState::peaking(sr, 11200.0, 2.0, 2.0), // Air
            BiquadState::peaking(sr, 16000.0, 1.0, 2.0), // Air
            BiquadState::peaking(sr, 20000.0, 0.0, 2.0), // Air
        ];

        // EQ Possible Bass - 20 bands focus on low end (sub-bass boost)
        let eq_possible_bass = vec![
            BiquadState::peaking(sr, 31.0, 7.0, 1.5),    // Sub bass - MAX BOOST
            BiquadState::peaking(sr, 45.0, 7.0, 1.5),    // Sub bass - MAX BOOST
            BiquadState::peaking(sr, 63.0, 6.0, 1.5),    // Bass
            BiquadState::peaking(sr, 90.0, 5.0, 1.5),    // Bass
            BiquadState::peaking(sr, 125.0, 4.0, 1.5),   // Bass
            BiquadState::peaking(sr, 180.0, 3.0, 1.5),   // Low mid
            BiquadState::peaking(sr, 250.0, 2.0, 1.5),   // Low mid
            BiquadState::peaking(sr, 355.0, 1.0, 2.0),   // Mid
            BiquadState::peaking(sr, 500.0, 0.0, 2.0),   // Mid
            BiquadState::peaking(sr, 710.0, 0.0, 2.0),   // Mid
            BiquadState::peaking(sr, 1000.0, 0.0, 2.0),  // Mid
            BiquadState::peaking(sr, 1400.0, 0.0, 2.0),  // Upper mid
            BiquadState::peaking(sr, 2000.0, 0.0, 2.0),  // Upper mid
            BiquadState::peaking(sr, 2800.0, 0.0, 2.0),  // Presence
            BiquadState::peaking(sr, 4000.0, 0.0, 2.0),  // Presence
            BiquadState::peaking(sr, 5600.0, 0.0, 2.0),  // Brilliance
            BiquadState::peaking(sr, 8000.0, 0.0, 2.0),  // Brilliance
            BiquadState::peaking(sr, 11200.0, 0.0, 2.0), // Air
            BiquadState::peaking(sr, 16000.0, 0.0, 2.0), // Air
            BiquadState::peaking(sr, 20000.0, 0.0, 2.0), // Air
        ];

        Self {
            sample_rate: sr,

            // Pitch shifter
            pitch_ratio,
            pitch_buffer: vec![0.0; pitch_buffer_size],
            pitch_read_pos: 0.0,
            pitch_write_pos: 0,

            // Echo (increased for more helmet effect)
            echo_buffer1: vec![0.0; echo_delay1],
            echo_buffer2: vec![0.0; echo_delay2],
            echo_idx1: 0,
            echo_idx2: 0,
            echo_feedback1: 0.45,  // Increased from 0.3
            echo_feedback2: 0.35,  // Increased from 0.25
            echo_wet: 0.5,         // Increased from 0.35

            // Comb filters for metallic resonance (helmet resonance)
            comb1: CombFilter::new(sr, 3.0, 0.6),   // 3ms delay = ~333Hz resonance
            comb2: CombFilter::new(sr, 5.0, 0.5),   // 5ms delay = ~200Hz resonance
            comb_mix: 0.4,  // Mix amount

            // Radio bandpass (300Hz - 3500Hz for radio transmitter effect)
            radio_filter: RadioBandpass::new(sr, 300.0, 3500.0),

            // Distortion for grit
            distortion: 0.3,

            // Compressors (increased makeup gains to prevent volume loss)
            comp_fat_snare: CompressorState::new(sr, -20.0, 4.0, 5.0, 100.0, 10.0),  // +10dB makeup
            comp_boomy_kick: CompressorState::new(sr, -15.0, 6.0, 1.0, 50.0, 8.0),   // +8dB makeup

            // EQ
            eq_home_theater,
            eq_bright_punchy,
            eq_possible_bass,

            // Mastering (ceiling raised to allow more volume)
            limiter: LimiterState::new(sr, -0.1, 100.0),

            // DeEsser
            deesser: DeEsserState::new(sr, 5000.0, -15.0, 6.0, 0.5, 30.0),
        }
    }

    /// Process samples in-place
    pub fn process(&mut self, samples: &mut [f32]) {
        for sample in samples.iter_mut() {
            *sample = self.process_sample(*sample);
        }
    }

    fn process_sample(&mut self, input: f32) -> f32 {
        // 1. Pitch shift with cubic interpolation
        let pitched = self.pitch_shift(input);

        // 2. Double echo (helmet resonance)
        let echoed = self.echo(pitched);

        // 3. Comb filters for metallic resonance
        let comb1_out = self.comb1.process(echoed);
        let comb2_out = self.comb2.process(echoed);
        let metallic = echoed * (1.0 - self.comb_mix) + (comb1_out + comb2_out) * 0.5 * self.comb_mix;

        // 4. Radio bandpass filter (cuts lows and highs for radio effect)
        let radio = self.radio_filter.process(metallic);

        // 5. Soft distortion for grit
        let distorted = self.soft_clip(radio, self.distortion);

        // 6. Fat Snare compressor
        let compressed1 = self.comp_fat_snare.process(distorted);

        // 7. EQ Home Theater
        let mut eq1 = compressed1;
        for filter in &mut self.eq_home_theater {
            eq1 = filter.process(eq1);
        }

        // 8. Boomy Kick compressor
        let compressed2 = self.comp_boomy_kick.process(eq1);

        // 9. EQ Bright and Punchy
        let mut eq2 = compressed2;
        for filter in &mut self.eq_bright_punchy {
            eq2 = filter.process(eq2);
        }

        // 10. EQ Possible Bass
        let mut eq3 = eq2;
        for filter in &mut self.eq_possible_bass {
            eq3 = filter.process(eq3);
        }

        // 11. Mastering limiter
        let limited = self.limiter.process(eq3);

        // 12. DeEsser
        let deessed = self.deesser.process(limited);

        deessed
    }

    /// Soft clipping distortion
    fn soft_clip(&self, input: f32, amount: f32) -> f32 {
        let drive = 1.0 + amount * 5.0;  // Drive factor
        let driven = input * drive;
        // Tanh soft clipping
        driven.tanh() / drive.tanh()  // Normalize to prevent volume loss
    }

    fn pitch_shift(&mut self, input: f32) -> f32 {
        // Write to circular buffer
        self.pitch_buffer[self.pitch_write_pos] = input;
        self.pitch_write_pos = (self.pitch_write_pos + 1) % self.pitch_buffer.len();

        // Cubic interpolation for high quality
        let buf_len = self.pitch_buffer.len() as f32;
        let read_pos = self.pitch_read_pos;
        let idx0 = (read_pos.floor() as usize + self.pitch_buffer.len() - 1) % self.pitch_buffer.len();
        let idx1 = read_pos.floor() as usize % self.pitch_buffer.len();
        let idx2 = (idx1 + 1) % self.pitch_buffer.len();
        let idx3 = (idx2 + 1) % self.pitch_buffer.len();

        let frac = read_pos - read_pos.floor();

        let y0 = self.pitch_buffer[idx0];
        let y1 = self.pitch_buffer[idx1];
        let y2 = self.pitch_buffer[idx2];
        let y3 = self.pitch_buffer[idx3];

        // Cubic interpolation (Catmull-Rom)
        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);

        let output = c0 + frac * (c1 + frac * (c2 + frac * c3));

        // Advance read position
        self.pitch_read_pos += self.pitch_ratio;
        if self.pitch_read_pos >= buf_len {
            self.pitch_read_pos -= buf_len;
        }

        output
    }

    fn echo(&mut self, input: f32) -> f32 {
        // Get delayed samples
        let delayed1 = self.echo_buffer1[self.echo_idx1];
        let delayed2 = self.echo_buffer2[self.echo_idx2];

        // Write new samples with feedback
        self.echo_buffer1[self.echo_idx1] = input + delayed1 * self.echo_feedback1;
        self.echo_buffer2[self.echo_idx2] = input + delayed2 * self.echo_feedback2;

        // Advance indices
        self.echo_idx1 = (self.echo_idx1 + 1) % self.echo_buffer1.len();
        self.echo_idx2 = (self.echo_idx2 + 1) % self.echo_buffer2.len();

        // Mix dry and wet
        let wet = (delayed1 + delayed2) * 0.5;
        input * (1.0 - self.echo_wet) + wet * self.echo_wet
    }
}

/// Process voice effects on a multi-channel buffer
pub fn process_voice_effects(
    buffer: &mut Vec<Vec<f32>>,
    sample_rate: u32,
    preset: &VoicePreset,
    processor: &mut Option<VoiceEffectProcessor>,
) {
    let Some(params) = preset.get_params() else {
        *processor = None;
        return;
    };

    // Initialize processor if needed
    if processor.is_none() {
        *processor = Some(VoiceEffectProcessor::new(sample_rate, params));
    }

    let proc = processor.as_mut().unwrap();

    // Process each channel
    for channel in buffer.iter_mut() {
        proc.process(channel);
    }
}
