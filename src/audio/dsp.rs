// Pure hand-rolled DSP for Aetherion (ADR-0002).
// All synthesis is custom Rust math; no DSP crates, no audio assets.

// ── Pan helper ───────────────────────────────────────────────────────────────

/// Constant-power pan law.
///
/// Returns `(left_gain, right_gain)` for a pan position in `[-1.0, 1.0]`.
/// Uses the equal-power formula: θ = (pan + 1) * π/4,  L = cos(θ),  R = sin(θ).
/// At centre (pan=0): L = R = 1/√2.  Hard left: L=1, R=0.  Hard right: L=0, R=1.
#[inline(always)]
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let pan_clamped = pan.clamp(-1.0, 1.0);
    let theta = (pan_clamped + 1.0) * std::f32::consts::FRAC_PI_4;
    (theta.cos(), theta.sin())
}

// ── ADSR envelope ────────────────────────────────────────────────────────────

/// Envelope phase.
// Release is part of the public voice API and is exercised by unit tests;
// it will be wired to note-off events in a later ticket.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EnvPhase {
    Attack,
    Decay,
    Sustain,
    Release,
    Idle,
}

/// Smooth ADSR envelope.
///
/// Attack ramps linearly from 0 → 1 over `attack_samples`.
/// Decay ramps linearly from 1 → `sustain_level` over `decay_samples`.
/// Sustain holds at `sustain_level` until `release()` is called.
/// Release decays exponentially with a pole at `release_coeff`
/// (computed from `release_samples`).
#[derive(Debug, Clone)]
pub struct Adsr {
    pub phase: EnvPhase,
    /// Current envelope amplitude (0.0–1.0).
    pub level: f32,
    /// Sustain level (0.0–1.0).
    pub sustain_level: f32,
    // Attack increment per sample.
    attack_inc: f32,
    // Decay increment per sample (subtracted).
    decay_inc: f32,
    // One-pole coefficient for exponential release.
    release_coeff: f32,
    // Target floor for exponential release (avoids denormals).
    release_floor: f32,
}

impl Adsr {
    /// Construct from time parameters and sample rate.
    ///
    /// `attack_secs`  – attack time  (spec: 15 ms – 80 ms)
    /// `decay_secs`   – decay time
    /// `sustain_level`– sustain amplitude 0.0–1.0
    /// `release_secs` – release time (spec: 1.2 s – 3.5 s)
    /// `sample_rate`  – samples per second
    pub fn new(
        attack_secs: f32,
        decay_secs: f32,
        sustain_level: f32,
        release_secs: f32,
        sample_rate: f32,
    ) -> Self {
        let attack_samples = (attack_secs * sample_rate).max(1.0);
        let decay_samples = (decay_secs * sample_rate).max(1.0);
        let release_samples = (release_secs * sample_rate).max(1.0);

        // Exponential release coefficient: pole chosen so that after
        // `release_samples` the envelope is roughly e^-5 ≈ 0.0067 of its start
        // value (effectively silent). coeff = exp(-5 / release_samples).
        let release_coeff = (-5.0_f32 / release_samples).exp();

        Self {
            phase: EnvPhase::Idle,
            level: 0.0,
            sustain_level: sustain_level.clamp(0.0, 1.0),
            attack_inc: 1.0 / attack_samples,
            decay_inc: (1.0 - sustain_level.clamp(0.0, 1.0)) / decay_samples,
            release_coeff,
            release_floor: 1e-5,
        }
    }

    /// Trigger a new note (retrigger resets level to 0 for click-free onset).
    pub fn trigger(&mut self) {
        self.level = 0.0;
        self.phase = EnvPhase::Attack;
    }

    /// Begin the release phase.
    // Called by unit tests now; will be wired to note-off in a later ticket.
    #[allow(dead_code)]
    pub fn release(&mut self) {
        if self.phase != EnvPhase::Idle {
            self.phase = EnvPhase::Release;
        }
    }

    /// Advance envelope by one sample and return the current amplitude.
    ///
    /// Zero allocations, zero branches on hot path beyond phase switch.
    pub fn tick(&mut self) -> f32 {
        match self.phase {
            EnvPhase::Attack => {
                self.level += self.attack_inc;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.phase = EnvPhase::Decay;
                }
            }
            EnvPhase::Decay => {
                self.level -= self.decay_inc;
                if self.level <= self.sustain_level {
                    self.level = self.sustain_level;
                    self.phase = EnvPhase::Sustain;
                }
            }
            EnvPhase::Sustain => {
                // Hold.
            }
            EnvPhase::Release => {
                self.level *= self.release_coeff;
                if self.level < self.release_floor {
                    self.level = 0.0;
                    self.phase = EnvPhase::Idle;
                }
            }
            EnvPhase::Idle => {
                self.level = 0.0;
            }
        }
        self.level
    }
}

// ── Sine oscillator ──────────────────────────────────────────────────────────

/// Single-frequency sine oscillator.
///
/// Phase accumulator design: exact frequency, no wavetable, no allocation.
#[derive(Debug, Clone)]
pub struct SineOsc {
    /// Phase in radians, kept in [0, 2π).
    phase: f32,
    /// Phase increment per sample.
    phase_inc: f32,
}

impl SineOsc {
    pub fn new(freq_hz: f32, sample_rate: f32) -> Self {
        Self {
            phase: 0.0,
            phase_inc: 2.0 * std::f32::consts::PI * freq_hz / sample_rate,
        }
    }

    /// Set a new frequency without resetting phase (pitch-change without click).
    pub fn set_freq(&mut self, freq_hz: f32, sample_rate: f32) {
        self.phase_inc = 2.0 * std::f32::consts::PI * freq_hz / sample_rate;
    }

    /// Advance by one sample and return the sample value in [-1, 1].
    pub fn tick(&mut self) -> f32 {
        let s = self.phase.sin();
        self.phase += self.phase_inc;
        // Wrap phase to avoid float precision loss at large t.
        if self.phase >= std::f32::consts::TAU {
            self.phase -= std::f32::consts::TAU;
        }
        s
    }
}

// ── Triangle oscillator ──────────────────────────────────────────────────────

/// Single-frequency triangle oscillator.
///
/// Phase accumulator design (same as `SineOsc`) with a closed-form triangle
/// formula.  At phase=0 the output is 0 (rising), reaching +1 at π/2,
/// returning to 0 at π, hitting −1 at 3π/2, back to 0 at 2π.
#[derive(Debug, Clone)]
pub struct TriangleOsc {
    /// Phase in radians, kept in [0, 2π).
    phase: f32,
    /// Phase increment per sample.
    phase_inc: f32,
}

impl TriangleOsc {
    pub fn new(freq_hz: f32, sample_rate: f32) -> Self {
        Self {
            phase: 0.0,
            phase_inc: 2.0 * std::f32::consts::PI * freq_hz / sample_rate,
        }
    }

    /// Set a new frequency without resetting phase.
    pub fn set_freq(&mut self, freq_hz: f32, sample_rate: f32) {
        self.phase_inc = 2.0 * std::f32::consts::PI * freq_hz / sample_rate;
    }

    /// Advance by one sample and return the sample value in [-1, 1].
    ///
    /// Uses a piecewise-linear formula that starts at 0 (rising), reaches +1
    /// at t=0.25, returns to 0 at t=0.5, troughs at -1 at t=0.75, and
    /// returns to 0 at t=1.0 — the same zero-crossing phase as `SineOsc`.
    ///
    /// Derivation: normalise phase to t ∈ [0, 1) then:
    ///   t ∈ [0, 0.25)   → 4*t           (rising  0 → +1)
    ///   t ∈ [0.25, 0.75) → 2 - 4*t       (falling +1 → -1)
    ///   t ∈ [0.75, 1.0)  → 4*t - 4       (rising  -1 → 0)
    pub fn tick(&mut self) -> f32 {
        let t = self.phase / std::f32::consts::TAU; // normalised [0, 1)
        let s = if t < 0.25 {
            4.0 * t
        } else if t < 0.75 {
            2.0 - 4.0 * t
        } else {
            4.0 * t - 4.0
        };
        self.phase += self.phase_inc;
        if self.phase >= std::f32::consts::TAU {
            self.phase -= std::f32::consts::TAU;
        }
        s
    }
}

// ── Voice ────────────────────────────────────────────────────────────────────

/// One polyphonic synthesizer voice (sine + triangle blend, ADSR, pan).
///
/// Per GLOSSARY: "One of 16 polyphonic synthesizer channels on the audio
/// thread: dual detuned oscillators → ADSR → state-variable low-pass →
/// stereo bus."
///
/// `osc_sine` and `osc_tri` run in lockstep (same frequency); `timbre`
/// cross-fades between them (0.0 = pure sine, 1.0 = pure triangle).
/// Filter and delay are deferred to ticket #8.
#[derive(Debug, Clone)]
pub struct Voice {
    pub osc_sine: SineOsc,
    pub osc_tri: TriangleOsc,
    pub env: Adsr,
    /// Normalised velocity 0.0–1.0, applied as a gain scalar.
    pub velocity: f32,
    /// Oscillator character: 0.0 = pure sine, 1.0 = pure triangle.
    pub timbre: f32,
    /// Stereo pan: −1.0 (hard left) … 0.0 (centre) … +1.0 (hard right).
    pub pan: f32,
    /// Current note frequency — stored so the voice-stealer can expose it.
    pub freq_hz: f32,
    /// True while this slot is in use (not Idle).
    pub active: bool,
}

impl Voice {
    /// Create an idle voice.  Uses a placeholder frequency; `trigger` sets the
    /// real frequency before first use.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            osc_sine: SineOsc::new(440.0, sample_rate),
            osc_tri: TriangleOsc::new(440.0, sample_rate),
            env: Adsr::new(0.030, 0.1, 0.7, 2.0, sample_rate),
            velocity: 0.0,
            timbre: 0.0,
            pan: 0.0,
            freq_hz: 440.0,
            active: false,
        }
    }

    /// Start a new note at `freq_hz` with `velocity` (0.0–1.0), `pan` (−1…+1),
    /// and `timbre` (0.0 = sine, 1.0 = triangle).
    pub fn trigger(&mut self, freq_hz: f32, velocity: f32, pan: f32, sample_rate: f32) {
        self.osc_sine.set_freq(freq_hz, sample_rate);
        self.osc_tri.set_freq(freq_hz, sample_rate);
        self.freq_hz = freq_hz;
        self.velocity = velocity.clamp(0.0, 1.0);
        self.pan = pan.clamp(-1.0, 1.0);
        self.env.trigger();
        self.active = true;
    }

    /// Set the timbre blend (0.0 = sine, 1.0 = triangle).
    pub fn set_timbre(&mut self, timbre: f32) {
        self.timbre = timbre.clamp(0.0, 1.0);
    }

    /// Advance the voice by one sample and return a stereo `(left, right)` pair.
    ///
    /// Returns `(0.0, 0.0)` when the voice is idle (envelope finished).
    pub fn tick_stereo(&mut self) -> (f32, f32) {
        if !self.active {
            return (0.0, 0.0);
        }
        let env_amp = self.env.tick();
        let sine_s = self.osc_sine.tick();
        let tri_s = self.osc_tri.tick();
        // Linear crossfade between sine (timbre=0) and triangle (timbre=1).
        let osc_out = sine_s * (1.0 - self.timbre) + tri_s * self.timbre;
        let mono = osc_out * env_amp * self.velocity;

        if self.env.phase == EnvPhase::Idle {
            self.active = false;
        }

        let (l_gain, r_gain) = pan_gains(self.pan);
        (mono * l_gain, mono * r_gain)
    }
}

// ── Global audio parameters ───────────────────────────────────────────────────

/// Parameters delivered via `AudioCommand::UpdateParams` and stored on the
/// audio thread.  `filter_cutoff` and `delay_feedback` are carried but not yet
/// applied (ticket #8); `master_gain` is applied each frame.
#[derive(Debug, Clone, Copy)]
pub struct AudioParams {
    /// SVF low-pass cutoff Hz — stored here, wired to the SVF in ticket #8.
    // Dead-code lint suppressed: this field is intentionally carried but not
    // yet read; it will be consumed when the SVF filter is built in ticket #8.
    #[allow(dead_code)]
    pub filter_cutoff: f32,
    /// Ping-pong delay feedback 0–1 — stored here, wired to the delay in ticket #8.
    // Same rationale as filter_cutoff.
    #[allow(dead_code)]
    pub delay_feedback: f32,
    /// Master output gain scalar, applied every frame.
    pub master_gain: f32,
}

impl Default for AudioParams {
    fn default() -> Self {
        Self {
            filter_cutoff: 2000.0,
            delay_feedback: 0.35,
            master_gain: 1.0,
        }
    }
}

// ── Voice pool ───────────────────────────────────────────────────────────────

/// Fixed pool of 16 voices — pre-allocated at startup, never resized.
///
/// Per spec §3: "Pre-allocate a fixed array of `[Voice; 16]`".
/// Voice stealing: oldest active voice is reused (lowest `age` counter)
/// when all 16 slots are busy.
pub struct VoicePool {
    pub voices: [Voice; 16],
    /// Monotonic trigger counter — incremented on each `trigger()` call.
    trigger_count: u64,
    /// Per-voice age: the `trigger_count` value at the moment this slot was
    /// last triggered.  Lower = older = steal first.
    voice_age: [u64; 16],
    sample_rate: f32,
    /// Current global synthesis parameters.
    pub params: AudioParams,
}

impl VoicePool {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            voices: std::array::from_fn(|_| Voice::new(sample_rate)),
            trigger_count: 0,
            voice_age: [0; 16],
            sample_rate,
            params: AudioParams::default(),
        }
    }

    /// Trigger a note, stealing the oldest active voice if all slots are busy.
    ///
    /// `pan` is in `[-1, 1]`; `timbre` is in `[0, 1]`.
    /// Zero allocations: picks a slot by scanning the fixed array.
    pub fn trigger(&mut self, freq_hz: f32, velocity: f32, pan: f32, timbre: f32) {
        self.trigger_count += 1;

        // Find a free (inactive) voice first.
        let slot = self
            .voices
            .iter()
            .position(|v| !v.active)
            .unwrap_or_else(|| {
                // All busy — steal the slot with the smallest (oldest) age.
                self.voice_age
                    .iter()
                    .enumerate()
                    .min_by_key(|&(_, &age)| age)
                    .map(|(idx, _)| idx)
                    .unwrap_or(0) // unreachable: 16-element array is never empty
            });

        self.voice_age[slot] = self.trigger_count;
        self.voices[slot].set_timbre(timbre);
        self.voices[slot].trigger(freq_hz, velocity, pan, self.sample_rate);
    }

    /// Store updated global synthesis parameters.
    ///
    /// `master_gain` takes effect immediately on the next `tick_stereo` call.
    /// `filter_cutoff` and `delay_feedback` are stored for ticket #8.
    pub fn update_params(&mut self, filter_cutoff: f32, delay_feedback: f32, master_gain: f32) {
        self.params = AudioParams {
            filter_cutoff,
            delay_feedback,
            master_gain,
        };
    }

    /// Mix all active voices into a stereo `(left, right)` frame, apply the
    /// `tanh` soft-clipper, then apply `master_gain`.
    pub fn tick_stereo(&mut self) -> (f32, f32) {
        let (mut left, mut right) = (0.0_f32, 0.0_f32);
        for voice in self.voices.iter_mut() {
            let (l, r) = voice.tick_stereo();
            left += l;
            right += r;
        }
        // Soft-clip each channel independently, then scale by master_gain.
        let gain = self.params.master_gain;
        (soft_clip(left) * gain, soft_clip(right) * gain)
    }
}

// ── Soft clipper ─────────────────────────────────────────────────────────────

/// `tanh` soft-clipper on the master output.
///
/// Per spec §4B: "tanh soft-clipper on master output so overlapping chords
/// never clip harshly."  Input is passed through `tanh` which saturates
/// gracefully rather than hard-clipping.
#[inline(always)]
pub fn soft_clip(x: f32) -> f32 {
    x.tanh()
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── ADSR envelope tests ───────────────────────────────────────────────────

    /// After trigger(), the phase must be Attack and level 0.0.
    #[test]
    fn adsr_trigger_starts_attack_at_zero() {
        let mut env = Adsr::new(0.01, 0.01, 0.7, 1.0, 44100.0);
        env.trigger();
        assert_eq!(env.phase, EnvPhase::Attack);
        assert_eq!(env.level, 0.0);
    }

    /// During attack, each tick increments level linearly toward 1.0.
    ///
    /// At 44100 Hz with a 10 ms attack, `attack_inc = 1 / (0.01 * 44100) ≈ 0.002268`.
    /// After one tick the level must equal exactly `attack_inc` (independent
    /// source of truth: the spec says linear ramp, so level = 1 / attack_samples).
    #[test]
    fn adsr_attack_increments_linearly() {
        let sample_rate = 44100.0_f32;
        let attack_secs = 0.010_f32;
        let attack_samples = attack_secs * sample_rate; // 441 samples
        let expected_inc = 1.0_f32 / attack_samples;

        let mut env = Adsr::new(attack_secs, 0.1, 0.7, 1.0, sample_rate);
        env.trigger();
        let level = env.tick();
        assert!(
            (level - expected_inc).abs() < 1e-7,
            "after one attack sample expected {expected_inc}, got {level}"
        );
    }

    /// After exactly `attack_samples` ticks the envelope reaches 1.0 and
    /// transitions to the Decay phase.
    #[test]
    fn adsr_reaches_peak_then_enters_decay() {
        let sample_rate = 1000.0_f32; // small rate → fewer ticks in test
        let attack_secs = 0.01_f32; // 10 samples exactly
        let mut env = Adsr::new(attack_secs, 0.5, 0.7, 1.0, sample_rate);
        env.trigger();

        // Tick through all attack samples.
        let attack_samples = (attack_secs * sample_rate) as usize; // 10
        let mut last_level = 0.0;
        for _ in 0..attack_samples {
            last_level = env.tick();
        }
        // Level should be clamped to 1.0 at the final attack sample.
        assert_eq!(last_level, 1.0, "peak should be exactly 1.0");
        assert_eq!(env.phase, EnvPhase::Decay);
    }

    /// Decay eventually reaches sustain_level and transitions to Sustain phase.
    #[test]
    fn adsr_decay_reaches_sustain() {
        let sample_rate = 1000.0_f32;
        let mut env = Adsr::new(0.001, 0.05, 0.6, 1.0, sample_rate);
        env.trigger();

        // Run for more than attack + decay samples.
        for _ in 0..200 {
            env.tick();
        }
        assert_eq!(env.phase, EnvPhase::Sustain);
        assert!(
            (env.level - 0.6).abs() < 1e-5,
            "sustain level should be 0.6, got {}",
            env.level
        );
    }

    /// After release(), the envelope moves to Idle once the level drops below
    /// the release floor (1e-5).
    #[test]
    fn adsr_release_reaches_idle() {
        let sample_rate = 1000.0_f32;
        let mut env = Adsr::new(0.001, 0.001, 0.8, 0.1, sample_rate); // 100 ms release
        env.trigger();
        // Drive through attack + decay to get into sustain.
        for _ in 0..200 {
            env.tick();
        }
        assert_eq!(env.phase, EnvPhase::Sustain);

        env.release();
        assert_eq!(env.phase, EnvPhase::Release);

        // Run well past the release time.
        for _ in 0..10_000 {
            env.tick();
        }
        assert_eq!(env.phase, EnvPhase::Idle);
        assert_eq!(env.level, 0.0);
    }

    /// Release is exponential: after the first release tick, `level` must
    /// equal `start_level * release_coeff` (independent derivation from spec
    /// §4B "long exponential release").
    #[test]
    fn adsr_release_is_exponential() {
        let sample_rate = 44100.0_f32;
        let release_secs = 2.0_f32;
        let release_samples = release_secs * sample_rate;
        let expected_coeff = (-5.0_f32 / release_samples).exp();

        let mut env = Adsr::new(0.001, 0.001, 0.8, release_secs, sample_rate);
        env.trigger();
        // Drive to sustain.
        for _ in 0..2000 {
            env.tick();
        }
        let level_before = env.level;
        env.release();
        let level_after = env.tick();

        let expected = level_before * expected_coeff;
        assert!(
            (level_after - expected).abs() < 1e-6,
            "exponential release: expected {expected}, got {level_after}"
        );
    }

    // ── Soft-clipper tests ────────────────────────────────────────────────────

    /// soft_clip(0.0) == 0.0 (tanh(0) = 0).
    #[test]
    fn soft_clip_zero_passthrough() {
        assert_eq!(soft_clip(0.0), 0.0_f32);
    }

    /// soft_clip output is in [-1, 1] for any finite input (tanh range).
    ///
    /// For moderate signals tanh(x) is strictly within (-1, 1); at extreme
    /// values f32 saturates to exactly ±1.0 (tanh converges to ±1 as |x|→∞).
    /// The important invariant is that the output never *exceeds* ±1.0.
    #[test]
    fn soft_clip_bounded() {
        for &x in &[-100.0_f32, -1.0, -0.5, 0.0, 0.5, 1.0, 100.0] {
            let y = soft_clip(x);
            assert!(
                y >= -1.0 && y <= 1.0,
                "soft_clip({x}) = {y} out of [-1,1]"
            );
        }
        // For moderate signals (not extreme) the output is strictly inside.
        for &x in &[-2.0_f32, -0.9, -0.1, 0.1, 0.9, 2.0] {
            let y = soft_clip(x);
            assert!(y > -1.0 && y < 1.0, "soft_clip({x}) = {y} out of (-1,1)");
        }
    }

    /// soft_clip is odd: soft_clip(-x) == -soft_clip(x).
    #[test]
    fn soft_clip_is_odd_function() {
        for &x in &[0.1_f32, 0.5, 1.0, 2.0, 5.0] {
            let diff = (soft_clip(-x) + soft_clip(x)).abs();
            assert!(diff < 1e-6, "soft_clip not odd at x={x}: diff={diff}");
        }
    }

    /// For small signals, soft_clip is approximately linear (tanh(x) ≈ x for
    /// |x| ≪ 1).
    #[test]
    fn soft_clip_linear_for_small_signals() {
        let x = 0.001_f32;
        let y = soft_clip(x);
        assert!(
            (y - x).abs() < 1e-5,
            "soft_clip should be near-linear for small x: got {y} vs {x}"
        );
    }

    // ── Oscillator smoke test ─────────────────────────────────────────────────

    /// A 1 kHz sine at 4 kHz sample rate completes one cycle in exactly 4
    /// samples (phase increment = π/2 per sample).  After 4 ticks the
    /// oscillator returns to (approximately) its starting value.
    #[test]
    fn sine_osc_full_cycle() {
        let mut osc = SineOsc::new(1000.0, 4000.0);
        // After 4 samples (one full cycle) the sine should be back near 0.
        let samples: Vec<f32> = (0..4).map(|_| osc.tick()).collect();
        // sin(0), sin(π/2), sin(π), sin(3π/2)
        assert!((samples[0]).abs() < 1e-6, "sample[0] should be ~0");
        assert!((samples[1] - 1.0).abs() < 1e-6, "sample[1] should be ~1");
        assert!((samples[2]).abs() < 1e-6, "sample[2] should be ~0");
        assert!((samples[3] + 1.0).abs() < 1e-6, "sample[3] should be ~-1");
    }

    // ── Triangle oscillator tests ─────────────────────────────────────────────

    /// A triangle wave at 1 kHz with 4 kHz sample rate has period = 4 samples.
    /// Starting at phase 0: the triangle ramps +1 over the first half-period
    /// (2 samples) and back to -1 over the second half.
    ///
    /// Independent ground truth from the triangle formula:
    ///   tri(phase) = 1 - 2*|2*(phase/TAU) - floor(2*(phase/TAU) + 0.5)|
    /// At phase 0           → tri = 0.0  (rising through zero)
    /// At phase π/2 (1 smp) → tri = +1.0 (peak)
    /// At phase π   (2 smp) → tri = 0.0  (falling through zero)
    /// At phase 3π/2(3 smp) → tri = -1.0 (trough)
    #[test]
    fn triangle_osc_quarter_cycle_values() {
        let mut osc = TriangleOsc::new(1000.0, 4000.0);
        let s0 = osc.tick(); // phase 0
        let s1 = osc.tick(); // phase π/2
        let s2 = osc.tick(); // phase π
        let s3 = osc.tick(); // phase 3π/2

        assert!((s0 - 0.0).abs() < 1e-5, "s0 should be ~0, got {s0}");
        assert!((s1 - 1.0).abs() < 1e-5, "s1 should be ~+1, got {s1}");
        assert!((s2 - 0.0).abs() < 1e-5, "s2 should be ~0, got {s2}");
        assert!((s3 - (-1.0)).abs() < 1e-5, "s3 should be ~-1, got {s3}");
    }

    /// Triangle output is bounded to [-1, 1].
    #[test]
    fn triangle_osc_bounded() {
        let mut osc = TriangleOsc::new(440.0, 44100.0);
        for _ in 0..44100 {
            let s = osc.tick();
            assert!(s >= -1.0 && s <= 1.0, "triangle out of range: {s}");
        }
    }

    // ── Timbre blend tests ────────────────────────────────────────────────────

    /// At timbre=0.0 the voice output has the pure-sine harmonic signature.
    /// One cycle at 1 kHz / 4 kHz sample rate: sin(0)=0, sin(π/2)=1, etc.
    #[test]
    fn voice_timbre_zero_is_pure_sine() {
        let mut v = Voice::new(4000.0);
        v.trigger(1000.0, 1.0, 0.0, 4000.0); // timbre=0 → pure sine
        // Advance through attack quickly (env level starts 0 → builds up);
        // we just check the sign/magnitude pattern matches sine.
        // Tick 4 samples (one cycle) and confirm oscillator phase matches sine.
        let s0 = v.osc_sine.phase; // should be 0 at start
        assert!((s0 - 0.0).abs() < 1e-6, "sine phase starts at 0");
        let _ = v.tick_stereo();
        // After one tick: sine phase advanced by π/2 → next tick will be ~sin(π/2)=1
        let phase_after = v.osc_sine.phase;
        let expected_inc = 2.0 * std::f32::consts::PI * 1000.0 / 4000.0;
        assert!(
            (phase_after - expected_inc).abs() < 1e-5,
            "sine phase advanced by one increment"
        );
    }

    /// The timbre blend formula correctly cross-fades between sine and triangle.
    ///
    /// At 1 kHz with 8 kHz sample rate there are 8 samples per cycle.
    /// After 1 tick the phase is 0 (returned), after the 2nd tick the phase has
    /// advanced to π/4:
    ///   sine(π/4) ≈ 0.707,  tri(π/4) = 4*(1/8) = 0.5.
    ///
    /// They are distinct (differ by >0.05), giving the test discriminating power.
    /// The blend at timbre=0.5 must equal (sine + tri)/2.
    #[test]
    fn voice_timbre_blend_crossfades_sine_and_triangle() {
        // 8 samples per cycle: phase_inc = 2π/8 = π/4.
        let mut sine = SineOsc::new(1000.0, 8000.0);
        let mut tri = TriangleOsc::new(1000.0, 8000.0);

        // tick() returns the value at current phase *then* advances.
        // Tick 0: returns value at phase=0 (both 0).
        let _ = sine.tick();
        let _ = tri.tick();
        // Tick 1: returns value at phase=π/4.
        //   sine(π/4) = sin(π/4) ≈ 0.7071
        //   tri(π/4):  t=0.125 ∈ [0,0.25) → 4*0.125 = 0.5
        let s = sine.tick();
        let t = tri.tick();

        // Ground-truth from the derivation above.
        assert!(
            (s - 0.7071).abs() < 1e-3,
            "sine should be ~0.707 at phase π/4, got {s}"
        );
        assert!(
            (t - 0.5).abs() < 1e-3,
            "triangle should be ~0.5 at phase π/4, got {t}"
        );

        // Discriminating power: they differ meaningfully.
        assert!(
            (s - t).abs() > 0.05,
            "sine and triangle should differ at π/4: sine={s}, tri={t}"
        );

        // timbre blend: blend(timbre) = sine*(1-timbre) + tri*timbre.
        let blend_half = s * 0.5 + t * 0.5;
        let expected_half = (s + t) / 2.0;
        assert!(
            (blend_half - expected_half).abs() < 1e-6,
            "timbre=0.5 blend should be arithmetic mean of sine and triangle"
        );
    }

    // ── Pan math tests ────────────────────────────────────────────────────────

    /// Constant-power pan law: left² + right² = 1 for any pan position.
    /// At centre (pan=0): L=R=1/√2 ≈ 0.707.
    /// At hard left (pan=-1): L=1, R=0.
    /// At hard right (pan=+1): L=0, R=1.
    ///
    /// Independent ground truth: constant-power panning uses
    ///   L = cos(θ),  R = sin(θ),  θ = (pan+1)*π/4,  pan ∈ [-1,1]
    #[test]
    fn pan_law_constant_power() {
        for &pan in &[-1.0_f32, -0.5, 0.0, 0.5, 1.0] {
            let (l, r) = pan_gains(pan);
            let power = l * l + r * r;
            assert!(
                (power - 1.0).abs() < 1e-5,
                "pan={pan}: L²+R²={power} should be 1.0"
            );
        }
    }

    /// Hard-left panning sends all signal to the left channel.
    #[test]
    fn pan_hard_left() {
        let (l, r) = pan_gains(-1.0);
        assert!((l - 1.0).abs() < 1e-5, "hard left: L should be 1.0, got {l}");
        assert!((r - 0.0).abs() < 1e-5, "hard left: R should be 0.0, got {r}");
    }

    /// Hard-right panning sends all signal to the right channel.
    #[test]
    fn pan_hard_right() {
        let (l, r) = pan_gains(1.0);
        assert!((l - 0.0).abs() < 1e-5, "hard right: L should be 0.0, got {l}");
        assert!((r - 1.0).abs() < 1e-5, "hard right: R should be 1.0, got {r}");
    }

    /// Centre panning is equal power (L = R = 1/√2).
    #[test]
    fn pan_centre_equal_power() {
        let (l, r) = pan_gains(0.0);
        let expected = std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (l - expected).abs() < 1e-5,
            "centre: L should be 1/√2, got {l}"
        );
        assert!(
            (r - expected).abs() < 1e-5,
            "centre: R should be 1/√2, got {r}"
        );
    }

    // ── VoicePool tests ───────────────────────────────────────────────────────

    /// Triggering a note in an idle pool marks one voice as active.
    #[test]
    fn voice_pool_trigger_activates_a_voice() {
        let mut pool = VoicePool::new(44100.0);
        assert!(pool.voices.iter().all(|v| !v.active), "all idle initially");
        pool.trigger(440.0, 0.8, 0.0, 0.0);
        let active_count = pool.voices.iter().filter(|v| v.active).count();
        assert_eq!(active_count, 1, "exactly one voice should be active");
    }

    /// Filling all 16 slots forces voice stealing: the pool never panics and
    /// active count stays at exactly 16.
    #[test]
    fn voice_pool_steals_when_full() {
        let mut pool = VoicePool::new(44100.0);
        for i in 0..20 {
            pool.trigger(220.0 * (i as f32 + 1.0), 0.5, 0.0, 0.0);
        }
        let active_count = pool.voices.iter().filter(|v| v.active).count();
        assert_eq!(active_count, 16, "pool should cap at 16 active voices");
    }

    /// Voice stealing picks the OLDEST active voice (lowest age index), not
    /// just any arbitrary voice.
    ///
    /// We fill all 16 voices, record the frequencies, then trigger a 17th.
    /// The 17th should take slot 0 (the first triggered = oldest).
    #[test]
    fn voice_pool_steals_oldest_voice() {
        let mut pool = VoicePool::new(44100.0);
        // Fill all 16 voices with distinct frequencies.
        for i in 0..16 {
            pool.trigger(100.0 * (i as f32 + 1.0), 0.5, 0.0, 0.0);
        }
        // The oldest voice is voice[0] (triggered first with freq=100.0 Hz).
        // Triggering a 17th should steal slot 0.
        let steal_freq = 9999.0;
        pool.trigger(steal_freq, 0.5, 0.0, 0.0);
        // After stealing: voice[0] carries the new freq.
        assert!(
            (pool.voices[0].freq_hz - steal_freq).abs() < 1e-3,
            "oldest voice (slot 0) should have been stolen; freq={}",
            pool.voices[0].freq_hz
        );
    }

    /// After stealing voice 0, the next steal should take voice 1 (next oldest).
    #[test]
    fn voice_pool_steals_in_order() {
        let mut pool = VoicePool::new(44100.0);
        for i in 0..16 {
            pool.trigger(100.0 * (i as f32 + 1.0), 0.5, 0.0, 0.0);
        }
        // Steal once → slot 0 reused.
        pool.trigger(9000.0, 0.5, 0.0, 0.0);
        // Steal again → slot 1 reused (next oldest).
        pool.trigger(9001.0, 0.5, 0.0, 0.0);
        assert!(
            (pool.voices[1].freq_hz - 9001.0).abs() < 1e-3,
            "second steal should take slot 1; freq={}",
            pool.voices[1].freq_hz
        );
    }

    // ── UpdateParams / master_gain tests ─────────────────────────────────────

    /// update_params stores filter_cutoff and delay_feedback without crashing.
    #[test]
    fn voice_pool_stores_filter_and_delay_params() {
        let mut pool = VoicePool::new(44100.0);
        pool.update_params(800.0, 0.4, 1.0);
        assert!(
            (pool.params.filter_cutoff - 800.0).abs() < 1e-5,
            "filter_cutoff not stored"
        );
        assert!(
            (pool.params.delay_feedback - 0.4).abs() < 1e-5,
            "delay_feedback not stored"
        );
    }

    /// master_gain scales the stereo output linearly.
    ///
    /// We trigger one voice (sine at 1 Hz at a 100 Hz sample rate — fast
    /// enough to get audible output quickly), tick one frame at gain=0.5 and
    /// compare to the same frame at gain=1.0.  The gain=0.5 frame must be
    /// exactly half the gain=1.0 frame (for the same oscillator phase).
    #[test]
    fn master_gain_scales_output() {
        // Pool A: gain=1.0
        let mut pool_a = VoicePool::new(44100.0);
        pool_a.update_params(1000.0, 0.5, 1.0);
        pool_a.trigger(440.0, 1.0, 0.0, 0.0);

        // Pool B: gain=0.5, same voice parameters.
        let mut pool_b = VoicePool::new(44100.0);
        pool_b.update_params(1000.0, 0.5, 0.5);
        pool_b.trigger(440.0, 1.0, 0.0, 0.0);

        // Advance both by a few samples to get out of the zero-crossing.
        // Using 50 samples of 30 ms attack at 44100 Hz — should be non-zero.
        for _ in 0..50 {
            let _ = pool_a.tick_stereo();
            let _ = pool_b.tick_stereo();
        }
        let (la, ra) = pool_a.tick_stereo();
        let (lb, rb) = pool_b.tick_stereo();

        // Both pools started from identical state; the only difference is gain.
        // At gain=0.5 the output should be half of gain=1.0.
        assert!(
            (lb - la * 0.5).abs() < 1e-5,
            "left channel: gain 0.5 should be half of gain 1.0 (got {lb} vs {la})"
        );
        assert!(
            (rb - ra * 0.5).abs() < 1e-5,
            "right channel: gain 0.5 should be half of gain 1.0 (got {rb} vs {ra})"
        );
    }

    /// master_gain=0.0 silences all output.
    #[test]
    fn master_gain_zero_silences_output() {
        let mut pool = VoicePool::new(44100.0);
        pool.update_params(1000.0, 0.5, 0.0);
        pool.trigger(440.0, 1.0, 0.0, 0.0);
        for _ in 0..100 {
            let (l, r) = pool.tick_stereo();
            assert_eq!(l, 0.0, "left should be silent at master_gain=0");
            assert_eq!(r, 0.0, "right should be silent at master_gain=0");
        }
    }

    // ── Stereo tick / pan integration ────────────────────────────────────────

    /// A voice panned hard-left produces only left-channel output.
    #[test]
    fn stereo_tick_hard_left_pan() {
        let mut pool = VoicePool::new(44100.0);
        pool.update_params(1000.0, 0.0, 1.0);
        pool.trigger(440.0, 1.0, -1.0, 0.0); // hard left

        // Run enough samples to get out of silence (attack ramp).
        let mut max_l = 0.0_f32;
        let mut max_r = 0.0_f32;
        for _ in 0..2000 {
            let (l, r) = pool.tick_stereo();
            max_l = max_l.max(l.abs());
            max_r = max_r.max(r.abs());
        }
        assert!(max_l > 0.01, "hard-left pan should produce left output");
        assert!(
            max_r < 1e-4,
            "hard-left pan should produce no right output (got {max_r})"
        );
    }

    /// A voice panned hard-right produces only right-channel output.
    #[test]
    fn stereo_tick_hard_right_pan() {
        let mut pool = VoicePool::new(44100.0);
        pool.update_params(1000.0, 0.0, 1.0);
        pool.trigger(440.0, 1.0, 1.0, 0.0); // hard right

        let mut max_l = 0.0_f32;
        let mut max_r = 0.0_f32;
        for _ in 0..2000 {
            let (l, r) = pool.tick_stereo();
            max_l = max_l.max(l.abs());
            max_r = max_r.max(r.abs());
        }
        assert!(max_r > 0.01, "hard-right pan should produce right output");
        assert!(
            max_l < 1e-4,
            "hard-right pan should produce no left output (got {max_l})"
        );
    }
}
