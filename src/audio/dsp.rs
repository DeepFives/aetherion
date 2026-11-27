// Pure hand-rolled DSP for Aetherion (ADR-0002).
// All synthesis is custom Rust math; no DSP crates, no audio assets.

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

// ── Voice ────────────────────────────────────────────────────────────────────

/// One polyphonic synthesizer voice (sine oscillator + ADSR).
///
/// Per GLOSSARY: "One of 16 polyphonic synthesizer channels on the audio
/// thread: dual detuned oscillators → ADSR → state-variable low-pass →
/// stereo bus."
///
/// For this tracer-bullet ticket: single sine oscillator + ADSR; filter and
/// delay are deferred.
#[derive(Debug, Clone)]
pub struct Voice {
    pub osc: SineOsc,
    pub env: Adsr,
    /// Normalised velocity 0.0–1.0, applied as a gain scalar.
    pub velocity: f32,
    /// True while this slot is in use (not Idle).
    pub active: bool,
}

impl Voice {
    /// Create an idle voice.  Uses a placeholder frequency; `trigger` sets the
    /// real frequency before first use.
    pub fn new(sample_rate: f32) -> Self {
        Self {
            osc: SineOsc::new(440.0, sample_rate),
            env: Adsr::new(0.030, 0.1, 0.7, 2.0, sample_rate),
            velocity: 0.0,
            active: false,
        }
    }

    /// Start a new note at `freq_hz` with `velocity` (0.0–1.0).
    pub fn trigger(&mut self, freq_hz: f32, velocity: f32, sample_rate: f32) {
        self.osc.set_freq(freq_hz, sample_rate);
        self.velocity = velocity.clamp(0.0, 1.0);
        self.env.trigger();
        self.active = true;
    }

    /// Advance the voice by one sample and return the output sample.
    ///
    /// Returns 0.0 when the voice is idle (envelope finished).
    pub fn tick(&mut self) -> f32 {
        if !self.active {
            return 0.0;
        }
        let env_amp = self.env.tick();
        let sample = self.osc.tick() * env_amp * self.velocity;
        if self.env.phase == EnvPhase::Idle {
            self.active = false;
        }
        sample
    }
}

// ── Voice pool ───────────────────────────────────────────────────────────────

/// Fixed pool of 16 voices — pre-allocated at startup, never resized.
///
/// Per spec §3: "Pre-allocate a fixed array of `[Voice; 16]`".
/// Voice stealing: oldest active voice is reused when all 16 are occupied.
pub struct VoicePool {
    voices: [Voice; 16],
    /// Round-robin cursor for voice stealing (always valid index 0–15).
    steal_cursor: usize,
    sample_rate: f32,
}

impl VoicePool {
    pub fn new(sample_rate: f32) -> Self {
        // Array construction without Default by using `std::array::from_fn`.
        Self {
            voices: std::array::from_fn(|_| Voice::new(sample_rate)),
            steal_cursor: 0,
            sample_rate,
        }
    }

    /// Trigger a note, stealing the oldest active voice if all slots are busy.
    ///
    /// Zero allocations: picks a slot by scanning the fixed array.
    pub fn trigger(&mut self, freq_hz: f32, velocity: f32) {
        // Find a free (inactive) voice first.
        let slot = self
            .voices
            .iter()
            .position(|v| !v.active)
            .unwrap_or_else(|| {
                // All busy — steal round-robin (oldest active).
                let s = self.steal_cursor;
                self.steal_cursor = (self.steal_cursor + 1) % 16;
                s
            });
        self.voices[slot].trigger(freq_hz, velocity, self.sample_rate);
    }

    /// Mix all active voices into one mono sample and apply the `tanh`
    /// soft-clipper on the master output.
    pub fn tick(&mut self) -> f32 {
        let mixed: f32 = self.voices.iter_mut().map(|v| v.tick()).sum();
        soft_clip(mixed)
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

    // ── VoicePool tests ───────────────────────────────────────────────────────

    /// Triggering a note in an idle pool marks one voice as active.
    #[test]
    fn voice_pool_trigger_activates_a_voice() {
        let mut pool = VoicePool::new(44100.0);
        assert!(pool.voices.iter().all(|v| !v.active), "all idle initially");
        pool.trigger(440.0, 0.8);
        let active_count = pool.voices.iter().filter(|v| v.active).count();
        assert_eq!(active_count, 1, "exactly one voice should be active");
    }

    /// Filling all 16 slots forces voice stealing: the pool never panics and
    /// active count stays at exactly 16.
    #[test]
    fn voice_pool_steals_when_full() {
        let mut pool = VoicePool::new(44100.0);
        for i in 0..20 {
            pool.trigger(220.0 * (i as f32 + 1.0), 0.5);
        }
        let active_count = pool.voices.iter().filter(|v| v.active).count();
        assert_eq!(active_count, 16, "pool should cap at 16 active voices");
    }
}
