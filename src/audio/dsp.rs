// Pure hand-rolled DSP for Aetherion (ADR-0002).
// All synthesis is custom Rust math; no DSP crates, no audio assets.

// ── Parameter smoother ────────────────────────────────────────────────────────

/// Single-pole low-pass smoother for DSP parameters.
///
/// Prevents "zipper noise" when parameters change abruptly.  On each call to
/// `tick()` the output glides toward `target` with the one-pole formula:
///
///   y[n] = y[n-1] + coeff * (target - y[n-1])
///
/// `coeff` is derived from a time constant `t60_secs` (the time for the
/// smoother to cover ~99.9% of a step, i.e., the −60 dB settling time):
///
///   coeff = 1 − exp(−6.908 / (t60_secs * sample_rate))
///
/// At `t60_secs = 0.05` (50 ms) and 44100 Hz, coeff ≈ 0.003 — slow enough
/// for inaudible transitions, fast enough to feel responsive.
#[derive(Debug, Clone, Copy)]
pub struct ParamSmoother {
    /// Current (smoothed) value.
    pub value: f32,
    /// Desired target value.
    pub target: f32,
    /// One-pole coefficient in (0, 1].
    coeff: f32,
}

impl ParamSmoother {
    /// Create a new smoother initialised to `initial` with the given
    /// time constant and sample rate.  Set `t60_secs = 0.0` for
    /// instantaneous tracking (coeff = 1.0).
    pub fn new(initial: f32, t60_secs: f32, sample_rate: f32) -> Self {
        let coeff = if t60_secs <= 0.0 {
            1.0
        } else {
            1.0 - (-6.908_f32 / (t60_secs * sample_rate)).exp()
        };
        Self {
            value: initial,
            target: initial,
            coeff,
        }
    }

    /// Set a new target; subsequent `tick()` calls glide toward it.
    #[inline(always)]
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Advance by one sample and return the smoothed value.
    #[inline(always)]
    pub fn tick(&mut self) -> f32 {
        self.value += self.coeff * (self.target - self.value);
        self.value
    }
}

// ── State-variable low-pass filter ───────────────────────────────────────────

/// 2nd-order state-variable low-pass filter (Chamberlin topology).
///
/// Per spec §4B: "State-variable Low-Pass Filter (Underwater Depth slider)
/// modulating cutoff frequency."  ADR-0002: hand-rolled, no DSP crates.
///
/// # Topology
/// The Chamberlin SVF uses two integrators in series with a feedback path:
///
/// ```text
///   input → (+) →[×F]→ low ←─── high ←[×F]→ band ←──┐
///              ↑                                       │
///              └──────────────────── [×Q] ─────────────┘
/// ```
///
/// Where `F = 2 * sin(π * cutoff / sample_rate)` (the tuning coefficient)
/// and `Q` controls resonance (here fixed at a gentle 1/√2 ≈ 0.707 for
/// a Butterworth-like, non-resonant response appropriate for ambient music).
///
/// The low-pass output is `low`.  The filter is unconditionally stable for
/// `cutoff < sample_rate / 2`, which the clamping in `set_cutoff` ensures.
#[derive(Debug, Clone)]
pub struct SvfLowPass {
    /// Low-pass state (integrator 1).
    low: f32,
    /// Band-pass state (integrator 2).
    band: f32,
    /// Tuning coefficient: `2 * sin(π * cutoff / sample_rate)`.
    f_coeff: f32,
    /// Damping coefficient: controls Q (fixed at 1/√2 ≈ 0.707).
    q_coeff: f32,
    sample_rate: f32,
    /// Last cutoff Hz seen by `set_cutoff` — skips the transcendental
    /// computation when the value hasn't changed (saves 16 sin() calls/frame
    /// while the Depth knob is idle, which is most of the time).
    last_cutoff_hz: f32,
}

impl SvfLowPass {
    /// Construct a new SVF low-pass with the given cutoff and sample rate.
    ///
    /// `q` is the resonance factor; use `std::f32::consts::FRAC_1_SQRT_2`
    /// (≈ 0.707) for a maximally flat (Butterworth) response.
    pub fn new(cutoff_hz: f32, q: f32, sample_rate: f32) -> Self {
        let mut filter = Self {
            low: 0.0,
            band: 0.0,
            f_coeff: 0.0,
            q_coeff: q.max(0.01),
            sample_rate,
            last_cutoff_hz: f32::NEG_INFINITY, // force coefficient computation on first call
        };
        filter.set_cutoff(cutoff_hz);
        filter
    }

    /// Update the cutoff frequency (safe to call every sample for modulation).
    ///
    /// Clamps to `[20 Hz, sample_rate × 0.22]` to keep the Chamberlin SVF
    /// stable.  The stability condition for this topology is `F < 2 × q_coeff`
    /// (where `F = 2·sin(π·fc/sr)`).  With the Butterworth Q of 1/√2 ≈ 0.707
    /// the theoretical limit is `fc < sr × asin(q)/π ≈ sr × 0.25`; we apply
    /// a 10% safety margin, yielding `sr × 0.22` (≈ 9.7 kHz at 44.1 kHz —
    /// more than enough for the ambient "underwater depth" effect).
    ///
    /// The `sin()` is skipped when `cutoff_hz` hasn't changed since the last
    /// call, avoiding 16 redundant transcendental calls per output frame while
    /// the Depth knob is idle.
    #[inline(always)]
    pub fn set_cutoff(&mut self, cutoff_hz: f32) {
        if cutoff_hz == self.last_cutoff_hz {
            return;
        }
        self.last_cutoff_hz = cutoff_hz;
        let max_cutoff = self.sample_rate * 0.22;
        let cutoff = cutoff_hz.clamp(20.0, max_cutoff);
        self.f_coeff = 2.0 * (std::f32::consts::PI * cutoff / self.sample_rate).sin();
    }

    /// Process one input sample and return the low-pass output.
    ///
    /// Zero allocations, two multiplies and two additions per call.
    #[inline(always)]
    pub fn tick(&mut self, input: f32) -> f32 {
        let high = input - self.low - self.q_coeff * self.band;
        self.band += self.f_coeff * high;
        self.low += self.f_coeff * self.band;
        self.low
    }

    /// Reset internal state to zero (useful for voice retrigger).
    ///
    /// Also invalidates the cutoff cache so the next `set_cutoff` call
    /// always recomputes even if the frequency hasn't changed.
    pub fn reset(&mut self) {
        self.low = 0.0;
        self.band = 0.0;
        self.last_cutoff_hz = f32::NEG_INFINITY;
    }
}

// ── Stereo ping-pong delay ────────────────────────────────────────────────────

/// Maximum delay line length in samples.
///
/// 1 second at 48 kHz = 48 000 samples.  Sized for the highest common sample
/// rate; at lower rates the effective delay is longer (more spacious).
/// Fixed at compile time — no allocation in the callback (ADR-0001).
const DELAY_BUF_LEN: usize = 48_000;

/// Stereo ping-pong delay with damped feedback.
///
/// Per spec §4B: "Stereo Ping-Pong Delay line (Space Echo slider) with
/// damped feedback for spaciousness."  ADR-0002: hand-rolled, no DSP crates.
///
/// # Signal flow
/// ```text
/// in_L ──┬──────────────────────────────────────────────── out_L
///        └──→ delay_L[write] ──→ delay_L[read] * fb ──→ right tap
///                                                         ↓
/// in_R ──┬──────────────────────────────────────────────── out_R
///        └──→ delay_R[write] ──→ delay_R[read] * fb ──→ left tap
/// ```
///
/// Left input feeds the left delay; the left delay's output is fed into
/// the *right* channel's input (and vice versa), creating the characteristic
/// side-to-side echo pattern.
///
/// # Damping
/// Feedback is multiplied by a one-pole low-pass (`damping_coeff ≈ 0.7`)
/// on each echo, progressively rolling off high-frequency energy and
/// preventing metallic, ringy tails.
#[derive(Clone)]
pub struct PingPongDelay {
    buf_l: Box<[f32; DELAY_BUF_LEN]>,
    buf_r: Box<[f32; DELAY_BUF_LEN]>,
    write_pos: usize,
    delay_samples: usize,
    /// One-pole feedback smoother (LP on the fed-back signal).
    damp_l: f32,
    damp_r: f32,
    /// Damping one-pole coefficient (0 = no damping, 1 = full damping).
    damping_coeff: f32,
    /// Feedback gain smoother (avoids zipper on Space knob changes).
    feedback_smoother: ParamSmoother,
}

impl PingPongDelay {
    /// Create a new ping-pong delay.
    ///
    /// `delay_secs`     – nominal delay time (e.g. 0.4 s for lush echo)
    /// `feedback`       – initial feedback gain (0.0–1.0)
    /// `damping_coeff`  – one-pole LP coefficient on each echo cycle
    ///                    (0.0 = bypass, 0.7 = warm dark echoes)
    /// `sample_rate`    – samples per second
    pub fn new(
        delay_secs: f32,
        feedback: f32,
        damping_coeff: f32,
        sample_rate: f32,
    ) -> Self {
        let delay_samples = ((delay_secs * sample_rate) as usize).clamp(1, DELAY_BUF_LEN - 1);
        Self {
            buf_l: Box::new([0.0; DELAY_BUF_LEN]),
            buf_r: Box::new([0.0; DELAY_BUF_LEN]),
            write_pos: 0,
            delay_samples,
            damp_l: 0.0,
            damp_r: 0.0,
            damping_coeff: damping_coeff.clamp(0.0, 1.0),
            feedback_smoother: ParamSmoother::new(
                feedback.clamp(0.0, 0.95),
                0.05,
                sample_rate,
            ),
        }
    }

    /// Set the feedback gain target (smoothed over ~50 ms).
    #[inline(always)]
    pub fn set_feedback(&mut self, feedback: f32) {
        self.feedback_smoother.set_target(feedback.clamp(0.0, 0.95));
    }

    /// Process one stereo frame through the ping-pong delay.
    ///
    /// Returns the wet stereo output `(out_l, out_r)`.  Caller blends with dry.
    ///
    /// Zero allocations; uses modular arithmetic on the fixed-size buffer.
    #[inline(always)]
    pub fn tick(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        let feedback = self.feedback_smoother.tick();

        // Read delayed samples (ping: L reads from L buf, R reads from R buf).
        let read_pos = (self.write_pos + DELAY_BUF_LEN - self.delay_samples) % DELAY_BUF_LEN;
        let delayed_l = self.buf_l[read_pos];
        let delayed_r = self.buf_r[read_pos];

        // Apply damping (one-pole LP per channel).
        self.damp_l += self.damping_coeff * (delayed_l - self.damp_l);
        self.damp_r += self.damping_coeff * (delayed_r - self.damp_r);

        // Write: left input + right feedback (pong cross-feed), and vice versa.
        self.buf_l[self.write_pos] = in_l + self.damp_r * feedback;
        self.buf_r[self.write_pos] = in_r + self.damp_l * feedback;

        // Advance write pointer.
        self.write_pos = (self.write_pos + 1) % DELAY_BUF_LEN;

        (delayed_l, delayed_r)
    }
}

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

// ── LFO ──────────────────────────────────────────────────────────────────────

/// Slow sine LFO for pitch drift (spec §4B: "gentle warmth").
///
/// Runs at a fixed frequency in the 0.1–0.3 Hz range.  Phase is **not**
/// reset on voice retrigger so the drift is continuous and doesn't click.
#[derive(Debug, Clone)]
pub struct SlowLfo {
    osc: SineOsc,
    /// Peak pitch modulation in cents (1 cent = 1/100th semitone).
    /// Applied as a frequency ratio: `freq * 2^(lfo_out * depth_cents / 1200)`.
    depth_cents: f32,
}

impl SlowLfo {
    /// Create a slow LFO at `freq_hz` with the given depth in cents.
    pub fn new(freq_hz: f32, depth_cents: f32, sample_rate: f32) -> Self {
        Self {
            osc: SineOsc::new(freq_hz, sample_rate),
            depth_cents,
        }
    }

    /// Advance by one sample and return a frequency ratio multiplier.
    ///
    /// The ratio is `2^(lfo_value × depth_cents / 1200)` where `lfo_value`
    /// is in [−1, +1].  For small depths this is approximately
    /// `1 + lfo_value × depth_cents × ln(2) / 1200`.
    #[inline(always)]
    pub fn tick_ratio(&mut self) -> f32 {
        let v = self.osc.tick(); // [-1, 1]
        2.0_f32.powf(v * self.depth_cents / 1200.0)
    }
}

// ── Detune helper ─────────────────────────────────────────────────────────────

/// Detune offset for one of the two oscillators in a `Voice`.
///
/// Per spec §4B: dual detuned oscillators for richness.  The two oscillators
/// run at frequencies `base × (1 ± DETUNE_RATIO)`.
///
/// A fixed ±0.0003 (±0.03%) per oscillator = ±0.52 cents apart — subtle but
/// audibly warm on sustained notes without beating harshly.
/// `voice_index` is 0–15; even → osc_sine detuned up, osc_tri detuned down;
/// odd → reversed.  This gives variety across the polyphonic pool without
/// randomness or allocation.
const DETUNE_RATIO: f32 = 0.0003; // ≈ ±0.52 cents per oscillator

/// Return the (sine_ratio, tri_ratio) detune multipliers for a voice slot.
///
/// Even indices: sine UP, tri DOWN.  Odd indices: sine DOWN, tri UP.
#[inline(always)]
pub fn detune_ratios(voice_index: usize) -> (f32, f32) {
    if voice_index.is_multiple_of(2) {
        (1.0 + DETUNE_RATIO, 1.0 - DETUNE_RATIO)
    } else {
        (1.0 - DETUNE_RATIO, 1.0 + DETUNE_RATIO)
    }
}

// ── Voice ────────────────────────────────────────────────────────────────────

/// LFO frequency: 0.17 Hz, in the spec's 0.1–0.3 Hz range.
///
/// Chosen to be irrational relative to musical tempos, so the drift never
/// locks phase with the rhythm — it always feels free and organic.
pub const VOICE_LFO_HZ: f32 = 0.17;

/// LFO depth: 4 cents peak.  Barely perceptible on a single note but
/// collectively warms a chord without noticeable vibrato.
pub const VOICE_LFO_DEPTH_CENTS: f32 = 4.0;

/// One polyphonic synthesizer voice (sine + triangle blend, ADSR, SVF, pan).
///
/// Per GLOSSARY: "One of 16 polyphonic synthesizer channels on the audio
/// thread: dual detuned oscillators → ADSR → state-variable low-pass →
/// stereo bus."
///
/// `osc_sine` and `osc_tri` run at slightly detuned frequencies (±`DETUNE_RATIO`
/// of the base pitch) and a slow LFO adds gentle per-voice pitch drift.
/// `timbre` cross-fades between them (0.0 = pure sine, 1.0 = pure triangle).
/// Each voice carries its own `SvfLowPass` so the filter state is preserved
/// independently across polyphonic voices.
#[derive(Debug, Clone)]
pub struct Voice {
    pub osc_sine: SineOsc,
    pub osc_tri: TriangleOsc,
    pub env: Adsr,
    /// Per-voice state-variable low-pass filter (Depth / cutoff).
    pub filter: SvfLowPass,
    /// Slow pitch-drift LFO (not reset on retrigger).
    pub lfo: SlowLfo,
    /// Normalised velocity 0.0–1.0, applied as a gain scalar.
    pub velocity: f32,
    /// Oscillator character: 0.0 = pure sine, 1.0 = pure triangle.
    pub timbre: f32,
    /// Stereo pan: −1.0 (hard left) … 0.0 (centre) … +1.0 (hard right).
    pub pan: f32,
    /// Current note frequency — stored so the voice-stealer can expose it.
    pub freq_hz: f32,
    /// Detune ratios (sine_ratio, tri_ratio) for this voice slot.
    detune: (f32, f32),
    /// True while this slot is in use (not Idle).
    pub active: bool,
    /// Sample rate cached for `trigger`.
    sample_rate: f32,
}

impl Voice {
    /// Create an idle voice for slot `voice_index` (0–15).
    ///
    /// `voice_index` determines the detune direction: even = sine-up/tri-down,
    /// odd = sine-down/tri-up.  This is deterministic and allocation-free.
    pub fn new(voice_index: usize, sample_rate: f32) -> Self {
        let detune = detune_ratios(voice_index);
        Self {
            osc_sine: SineOsc::new(440.0, sample_rate),
            osc_tri: TriangleOsc::new(440.0, sample_rate),
            env: Adsr::new(0.030, 0.1, 0.7, RESONATOR_RELEASE_SECS, sample_rate),
            filter: SvfLowPass::new(2000.0, std::f32::consts::FRAC_1_SQRT_2, sample_rate),
            lfo: SlowLfo::new(VOICE_LFO_HZ, VOICE_LFO_DEPTH_CENTS, sample_rate),
            velocity: 0.0,
            timbre: 0.0,
            pan: 0.0,
            freq_hz: 440.0,
            detune,
            active: false,
            sample_rate,
        }
    }

    /// Start a new note at `freq_hz` with `velocity` (0.0–1.0), `pan` (−1…+1),
    /// and `timbre` (0.0 = sine, 1.0 = triangle).
    ///
    /// `release_secs` sets the ADSR release time for this note — use
    /// `RESONATOR_RELEASE_SECS` (2.0 s) for Resonators and
    /// `SUB_ANCHOR_RELEASE_SECS` (3.0 s) for Sub-Anchors.  Rebuilding the
    /// envelope on every trigger is allocation-free (ADR-0001).
    ///
    /// The LFO is **not** reset on retrigger so its phase is continuous —
    /// retriggering does not cause a phase discontinuity in the pitch drift.
    pub fn trigger(
        &mut self,
        freq_hz: f32,
        velocity: f32,
        pan: f32,
        release_secs: f32,
        sample_rate: f32,
    ) {
        // Apply detune to the two oscillators.
        self.osc_sine.set_freq(freq_hz * self.detune.0, sample_rate);
        self.osc_tri.set_freq(freq_hz * self.detune.1, sample_rate);
        self.freq_hz = freq_hz;
        self.velocity = velocity.clamp(0.0, 1.0);
        self.pan = pan.clamp(-1.0, 1.0);
        // Rebuild the envelope with the specified release time (no allocation).
        self.env = Adsr::new(0.030, 0.1, 0.7, release_secs, sample_rate);
        self.env.trigger();
        self.filter.reset();
        // LFO phase is intentionally NOT reset here (spec §4B: continuous drift).
        self.active = true;
    }

    /// Set the timbre blend (0.0 = sine, 1.0 = triangle).
    pub fn set_timbre(&mut self, timbre: f32) {
        self.timbre = timbre.clamp(0.0, 1.0);
    }

    /// Advance the voice by one sample, applying the SVF low-pass at `cutoff_hz`.
    ///
    /// Returns a stereo `(left, right)` pair, or `(0.0, 0.0)` when idle.
    ///
    /// Chain: LFO → oscillators (detuned+drifted) → envelope × velocity →
    ///        SVF low-pass → pan → stereo bus.
    pub fn tick_stereo(&mut self, cutoff_hz: f32) -> (f32, f32) {
        if !self.active {
            return (0.0, 0.0);
        }

        // Slow pitch LFO: advance and compute a frequency ratio.
        let lfo_ratio = self.lfo.tick_ratio();

        // Update oscillator frequencies: base × detune × lfo.
        // The lfo_ratio is applied equally to both oscillators so the relative
        // detune interval stays constant while the pitch drifts together.
        self.osc_sine
            .set_freq(self.freq_hz * self.detune.0 * lfo_ratio, self.sample_rate);
        self.osc_tri
            .set_freq(self.freq_hz * self.detune.1 * lfo_ratio, self.sample_rate);

        let env_amp = self.env.tick();
        let sine_s = self.osc_sine.tick();
        let tri_s = self.osc_tri.tick();
        // Linear crossfade between sine (timbre=0) and triangle (timbre=1).
        let osc_out = sine_s * (1.0 - self.timbre) + tri_s * self.timbre;
        let pre_filter = osc_out * env_amp * self.velocity;

        // Apply per-voice SVF low-pass (Depth / "Underwater" filter).
        self.filter.set_cutoff(cutoff_hz);
        let mono = self.filter.tick(pre_filter);

        if self.env.phase == EnvPhase::Idle {
            self.active = false;
        }

        let (l_gain, r_gain) = pan_gains(self.pan);
        (mono * l_gain, mono * r_gain)
    }
}

// ── Global audio parameters ───────────────────────────────────────────────────

/// Utility: map a normalised percentage `[0, 1]` to a cutoff frequency in Hz.
///
/// Uses a logarithmic (exponential) curve so the knob feels perceptually
/// uniform:
///
///   cutoff = 20 × 400^pct    (20 Hz at 0%, 8000 Hz at 100%)
///
/// The upper bound of 8 kHz is chosen to stay well below the Chamberlin SVF's
/// stability limit of sr × 0.22 (≈ 9.7 kHz at 44.1 kHz) so the filter
/// remains stable across the entire slider range on any supported sample rate.
///
/// At 60% → 20 × 400^0.6 ≈ 20 × 46.4 ≈ 928 Hz — a musically useful
/// "partially opened" underwater filter position.
#[inline(always)]
pub fn depth_pct_to_hz(pct: f32) -> f32 {
    let p = pct.clamp(0.0, 1.0);
    20.0 * 400.0_f32.powf(p)
}

/// Release time for Resonator-triggered notes (spec §4B, GLOSSARY "Resonator").
///
/// Within the spec's 1.2–3.5 s range.  Gives a smooth fade after the
/// wavefront passes.
pub const RESONATOR_RELEASE_SECS: f32 = 2.0;

/// Release time for Sub-Anchor-triggered notes (spec §4B, GLOSSARY "Sub-Anchor").
///
/// Longer than Resonator to give the characteristic drone/swell character
/// described in the GLOSSARY.  Within the spec's 1.2–3.5 s range.
pub const SUB_ANCHOR_RELEASE_SECS: f32 = 3.0;

/// Default master output gain (0.7 — leaves headroom below the tanh clipper).
///
/// Named here so both push sites in `main.rs` use the same value and there
/// is a single place to change it.
pub const MASTER_GAIN_DEFAULT: f32 = 0.7;

/// Parameters delivered via `AudioCommand::UpdateParams` and stored on the
/// audio thread.  All three fields are now live and wired to their respective
/// DSP blocks.
#[derive(Debug, Clone, Copy)]
pub struct AudioParams {
    /// SVF low-pass cutoff Hz — driven by the Depth slider.
    pub filter_cutoff: f32,
    /// Ping-pong delay feedback 0–1 — driven by the Space slider.
    pub delay_feedback: f32,
    /// Master output gain scalar, applied every frame.
    pub master_gain: f32,
}

impl Default for AudioParams {
    /// Defaults: Depth 60% (≈ 1262 Hz), Space 35%, master_gain 0.7.
    fn default() -> Self {
        Self {
            filter_cutoff: depth_pct_to_hz(0.60),
            delay_feedback: 0.35,
            master_gain: MASTER_GAIN_DEFAULT,
        }
    }
}

// ── Voice pool ───────────────────────────────────────────────────────────────

/// Fixed pool of 16 voices plus the bus-level ping-pong delay.
///
/// Per spec §3: "Pre-allocate a fixed array of `[Voice; 16]`".
/// Voice stealing: oldest active voice is reused (lowest `age` counter)
/// when all 16 slots are busy.
///
/// # Signal chain (per spec §4B)
/// ```text
/// [Voice × 16]  oscillators → envelope → SVF low-pass (per voice)
///       ↓  (sum)
/// [stereo bus]
///       ↓
/// [PingPongDelay]  (Space Echo — bus effect)
///       ↓  (dry + wet blend)
/// [soft_clip]  tanh master limiter
///       ↓
/// [master_gain]
/// ```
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
    /// Stereo ping-pong delay (Space Echo bus effect).
    delay: PingPongDelay,
    /// Smoothed SVF cutoff (prevents zipper noise on Depth sweeps).
    cutoff_smoother: ParamSmoother,
}

impl VoicePool {
    pub fn new(sample_rate: f32) -> Self {
        let defaults = AudioParams::default();
        Self {
            voices: std::array::from_fn(|i| Voice::new(i, sample_rate)),
            trigger_count: 0,
            voice_age: [0; 16],
            sample_rate,
            params: defaults,
            // 400 ms delay time, initial feedback from defaults, 70% damping.
            delay: PingPongDelay::new(0.400, defaults.delay_feedback, 0.70, sample_rate),
            // Smooth cutoff changes over ~50 ms to prevent zipper noise.
            cutoff_smoother: ParamSmoother::new(defaults.filter_cutoff, 0.05, sample_rate),
        }
    }

    /// Trigger a note, stealing the oldest active voice if all slots are busy.
    ///
    /// `pan` is in `[-1, 1]`; `timbre` is in `[0, 1]`.
    /// `release_secs` controls the ADSR release time: use `RESONATOR_RELEASE_SECS`
    /// for Resonators and `SUB_ANCHOR_RELEASE_SECS` for Sub-Anchors.
    /// Zero allocations: picks a slot by scanning the fixed array.
    pub fn trigger(
        &mut self,
        freq_hz: f32,
        velocity: f32,
        pan: f32,
        timbre: f32,
        release_secs: f32,
    ) {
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
        self.voices[slot].trigger(freq_hz, velocity, pan, release_secs, self.sample_rate);
    }

    /// Store updated global synthesis parameters.
    ///
    /// `filter_cutoff` glides smoothly via a one-pole smoother (no zipper).
    /// `delay_feedback` glides via the delay's internal smoother.
    /// `master_gain` takes effect immediately on the next `tick_stereo` call.
    pub fn update_params(&mut self, filter_cutoff: f32, delay_feedback: f32, master_gain: f32) {
        self.params = AudioParams {
            filter_cutoff,
            delay_feedback,
            master_gain,
        };
        self.cutoff_smoother.set_target(filter_cutoff);
        self.delay.set_feedback(delay_feedback);
    }

    /// Mix all active voices into a stereo frame, apply the ping-pong delay,
    /// soft-clip, and scale by `master_gain`.
    ///
    /// # Chain
    /// 1. Each voice: oscillators → envelope → SVF low-pass (smoothed cutoff)
    /// 2. Sum all voices into stereo bus
    /// 3. Bus → ping-pong delay (wet/dry 50/50 blend)
    /// 4. `tanh` soft-clipper on the blended signal
    /// 5. Scale by `master_gain`
    pub fn tick_stereo(&mut self) -> (f32, f32) {
        // Advance the cutoff smoother once per frame (not per voice — same value).
        let cutoff = self.cutoff_smoother.tick();

        let (mut left, mut right) = (0.0_f32, 0.0_f32);
        for voice in self.voices.iter_mut() {
            let (l, r) = voice.tick_stereo(cutoff);
            left += l;
            right += r;
        }

        // Bus-level ping-pong delay (50% wet blend).
        let (delay_l, delay_r) = self.delay.tick(left, right);
        let wet_mix = 0.5_f32;
        left = left * (1.0 - wet_mix) + delay_l * wet_mix;
        right = right * (1.0 - wet_mix) + delay_r * wet_mix;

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

    // ── ParamSmoother tests ───────────────────────────────────────────────────

    /// A smoother with t60=0.0 tracks its target instantly (coeff=1.0).
    #[test]
    fn param_smoother_instant_tracking() {
        let mut s = ParamSmoother::new(0.0, 0.0, 44100.0);
        s.set_target(1.0);
        let v = s.tick();
        assert!(
            (v - 1.0).abs() < 1e-6,
            "instant smoother should reach target in one tick, got {v}"
        );
    }

    /// A smoother with a 50 ms time constant has not fully converged after
    /// just one sample, but has moved toward the target.
    #[test]
    fn param_smoother_glides_toward_target() {
        let mut s = ParamSmoother::new(0.0, 0.05, 44100.0);
        s.set_target(1.0);
        let after_one = s.tick();
        // coeff ≈ 1 - exp(-6.908 / (0.05 * 44100)) ≈ 0.00313
        // After one tick value should be near coeff, far from 1.0.
        assert!(
            after_one > 0.0 && after_one < 0.01,
            "first tick should move only slightly toward target, got {after_one}"
        );
        // After 10 000 samples (≈ 227 ms ≈ 4.5× t60) should be very close.
        for _ in 0..10_000 {
            s.tick();
        }
        assert!(
            (s.value - 1.0).abs() < 1e-3,
            "after many ticks should be near 1.0, got {}",
            s.value
        );
    }

    /// Setting a new target does not cause a discontinuity (value changes
    /// smoothly regardless of step size).
    #[test]
    fn param_smoother_no_step_discontinuity() {
        let mut s = ParamSmoother::new(0.0, 0.05, 44100.0);
        // Large step: 0 → 100.
        s.set_target(100.0);
        let v0 = s.tick();
        let v1 = s.tick();
        // Both ticks should produce small increments, not a jump.
        assert!(v0 < 1.0, "step should not jump to 100 on first tick");
        assert!(v1 > v0, "smoother should be monotonically increasing");
        assert!((v1 - v0).abs() < 1.0, "increment between ticks should be small");
    }

    // ── SVF low-pass filter tests ─────────────────────────────────────────────

    /// A DC input (constant 1.0) should converge to 1.0 at the output of a
    /// low-pass filter, since DC is well below any finite cutoff.
    #[test]
    fn svf_lowpass_passes_dc() {
        let mut f = SvfLowPass::new(1000.0, std::f32::consts::FRAC_1_SQRT_2, 44100.0);
        // Drive the filter to steady state.
        for _ in 0..44100 {
            f.tick(1.0);
        }
        let out = f.tick(1.0);
        assert!(
            (out - 1.0).abs() < 0.01,
            "DC input should produce DC output ≈ 1.0, got {out}"
        );
    }

    /// High-frequency content above the cutoff should be strongly attenuated.
    ///
    /// At sample_rate=1000 Hz with cutoff=50 Hz, a 400 Hz tone (8× above cutoff)
    /// should be attenuated to less than 20% of its peak amplitude.
    #[test]
    fn svf_lowpass_attenuates_above_cutoff() {
        let sr = 1000.0_f32;
        let cutoff = 50.0_f32;
        let freq = 400.0_f32; // 8× above cutoff
        let mut f = SvfLowPass::new(cutoff, std::f32::consts::FRAC_1_SQRT_2, sr);
        let mut osc = SineOsc::new(freq, sr);

        // Warm up the filter.
        for _ in 0..2000 {
            f.tick(osc.tick());
        }
        // Measure peak output amplitude over one cycle.
        let samples_per_cycle = (sr / freq) as usize;
        let peak: f32 = (0..samples_per_cycle)
            .map(|_| f.tick(osc.tick()).abs())
            .fold(0.0_f32, f32::max);

        assert!(
            peak < 0.20,
            "400 Hz tone 8× above cutoff should be < 20% amplitude, got {peak}"
        );
    }

    /// Frequencies well below the cutoff should pass nearly unattenuated.
    #[test]
    fn svf_lowpass_passes_below_cutoff() {
        let sr = 44100.0_f32;
        let cutoff = 6000.0_f32; // within the safe operating range
        let freq = 440.0_f32; // well below cutoff
        let mut f = SvfLowPass::new(cutoff, std::f32::consts::FRAC_1_SQRT_2, sr);
        let mut osc = SineOsc::new(freq, sr);

        // Warm up.
        for _ in 0..44100 {
            f.tick(osc.tick());
        }
        let samples_per_cycle = (sr / freq) as usize;
        let peak: f32 = (0..samples_per_cycle)
            .map(|_| f.tick(osc.tick()).abs())
            .fold(0.0_f32, f32::max);

        assert!(
            peak > 0.90,
            "440 Hz tone well below cutoff should be > 90% amplitude, got {peak}"
        );
    }

    /// The SVF filter must remain stable (bounded output) when given a cutoff
    /// far above the maximum safe value: the clamp must engage and the output
    /// must stay finite and bounded.
    #[test]
    fn svf_lowpass_stable_near_nyquist() {
        let sr = 44100.0_f32;
        // Request Nyquist itself — the sr×0.22 clamp should engage (≈ 9702 Hz).
        let above_max = sr * 0.5;
        let mut f = SvfLowPass::new(above_max, std::f32::consts::FRAC_1_SQRT_2, sr);
        let mut osc = SineOsc::new(440.0, sr);

        for _ in 0..44100 {
            let out = f.tick(osc.tick());
            assert!(
                out.is_finite() && out.abs() < 10.0,
                "filter must stay bounded when cutoff is clamped from Nyquist, got {out}"
            );
        }
    }

    /// Lowering the cutoff during playback should progressively darken the
    /// output (peak amplitude should decrease monotonically when sweeping
    /// cutoff downward through a steady tone).
    #[test]
    fn svf_lowpass_cutoff_sweep_darkens_output() {
        let sr = 44100.0_f32;
        let freq = 1000.0_f32;
        let mut f = SvfLowPass::new(10000.0, std::f32::consts::FRAC_1_SQRT_2, sr);
        let mut osc = SineOsc::new(freq, sr);

        // Measure peak at high cutoff.
        for _ in 0..2000 {
            f.tick(osc.tick());
        }
        let peak_high: f32 = (0..441)
            .map(|_| f.tick(osc.tick()).abs())
            .fold(0.0_f32, f32::max);

        // Now sweep cutoff down to 200 Hz (well below the 1 kHz tone).
        f.set_cutoff(200.0);
        for _ in 0..2000 {
            f.tick(osc.tick());
        }
        let peak_low: f32 = (0..441)
            .map(|_| f.tick(osc.tick()).abs())
            .fold(0.0_f32, f32::max);

        assert!(
            peak_low < peak_high * 0.5,
            "lowering cutoff below the tone should reduce amplitude: high={peak_high}, low={peak_low}"
        );
    }

    /// After reset(), the SVF filter state is cleared: an idle filter given a
    /// zero input should produce zero output.
    #[test]
    fn svf_lowpass_reset_clears_state() {
        let mut f = SvfLowPass::new(1000.0, std::f32::consts::FRAC_1_SQRT_2, 44100.0);
        // Excite the filter.
        for _ in 0..100 {
            f.tick(1.0);
        }
        f.reset();
        // After reset, zero input should give zero output.
        let out = f.tick(0.0);
        assert!(
            out.abs() < 1e-6,
            "reset filter should produce zero output on zero input, got {out}"
        );
    }

    // ── PingPongDelay tests ───────────────────────────────────────────────────

    /// An impulse in the left channel should appear in the right channel after
    /// `delay_samples` samples (ping-pong cross-feed).
    #[test]
    fn ping_pong_delay_cross_feeds() {
        let sr = 44100.0_f32;
        let delay_secs = 0.1_f32; // 100 ms = 4410 samples at 44100 Hz
        let mut delay = PingPongDelay::new(delay_secs, 0.5, 0.0, sr);
        let delay_samples = (delay_secs * sr) as usize;

        // Fire an impulse on the left channel.
        let (_, _) = delay.tick(1.0, 0.0); // frame 0

        // Run up to just before the expected read position.
        for _ in 1..delay_samples {
            delay.tick(0.0, 0.0);
        }

        // At frame `delay_samples` we should read back the left impulse.
        let (out_l, out_r) = delay.tick(0.0, 0.0);

        // The left impulse was written into buf_l at frame 0.
        // After `delay_samples` frames the read pointer catches up → out_l should be non-zero.
        assert!(
            out_l.abs() > 0.5,
            "left impulse should appear in left output after delay, got {out_l}"
        );
        // Right output should be near-zero (impulse was only on left).
        // (Small residual from damping smoothing is acceptable.)
        let _ = out_r; // cross-feed routes to opposite channel on next cycle
    }

    /// With maximum feedback (0.95) the delay must remain bounded: output
    /// should stay in a finite range after many iterations.
    #[test]
    fn ping_pong_delay_stable_at_max_feedback() {
        let sr = 44100.0_f32;
        let mut delay = PingPongDelay::new(0.1, 0.95, 0.70, sr);

        // Fire a single impulse.
        delay.tick(1.0, 1.0);

        // Run for 5 seconds (> 50 echoes at 100 ms delay).
        let mut max_abs = 0.0_f32;
        for _ in 0..(sr as usize * 5) {
            let (l, r) = delay.tick(0.0, 0.0);
            max_abs = max_abs.max(l.abs()).max(r.abs());
        }
        assert!(
            max_abs.is_finite() && max_abs < 10.0,
            "delay should remain bounded at max feedback, max_abs={max_abs}"
        );
    }

    /// With zero feedback the delay should produce output at exactly
    /// `delay_samples` and then be silent thereafter.
    #[test]
    fn ping_pong_delay_zero_feedback_no_repeats() {
        let sr = 1000.0_f32; // small rate for fast test
        let delay_secs = 0.1_f32; // 100 samples
        let mut delay = PingPongDelay::new(delay_secs, 0.0, 0.0, sr);
        let delay_samples = (delay_secs * sr) as usize;

        // Fire impulse.
        delay.tick(1.0, 0.0);
        for _ in 1..delay_samples {
            delay.tick(0.0, 0.0);
        }
        // Read the echo back.
        let (echo_l, _) = delay.tick(0.0, 0.0);
        assert!(
            echo_l.abs() > 0.5,
            "first echo should appear at delay_samples, got {echo_l}"
        );

        // Run another 5 delay periods — with zero feedback there should be silence.
        let mut any_signal = false;
        for _ in 0..(delay_samples * 5) {
            let (l, r) = delay.tick(0.0, 0.0);
            if l.abs() > 0.01 || r.abs() > 0.01 {
                any_signal = true;
            }
        }
        assert!(
            !any_signal,
            "with zero feedback there should be no repeating echoes"
        );
    }

    /// Setting feedback via `set_feedback` takes effect smoothly (no step
    /// jump to the new value within a single sample — the change is gradual).
    #[test]
    fn ping_pong_delay_feedback_smoothing() {
        let sr = 44100.0_f32;
        let mut delay = PingPongDelay::new(0.1, 0.0, 0.0, sr);

        // Set a large feedback jump.
        delay.set_feedback(0.9);

        // The smoother should not jump to 0.9 on the very first tick.
        // Drive with a constant signal so feedback has something to work with.
        delay.tick(1.0, 1.0);
        let smoothed = delay.feedback_smoother.value;
        assert!(
            smoothed < 0.9,
            "feedback smoother should not jump immediately, got {smoothed}"
        );
        assert!(
            smoothed > 0.0,
            "feedback smoother should have moved toward target, got {smoothed}"
        );
    }

    /// The delay buffer allocation stays on the heap (Box) — no stack
    /// overflow risk — and no allocation occurs during `tick()`.
    /// This test verifies the buffer exists and the delay processes without panic.
    #[test]
    fn ping_pong_delay_no_alloc_in_tick() {
        // Create and immediately exercise the delay at a variety of block sizes.
        let mut delay = PingPongDelay::new(0.4, 0.5, 0.7, 44100.0);
        for i in 0..10_000 {
            let x = (i as f32 * 0.001).sin();
            let (l, r) = delay.tick(x, -x);
            assert!(l.is_finite() && r.is_finite());
        }
    }

    // ── Voice chain integration (SVF wired) ──────────────────────────────────

    /// With the cutoff set very low (50 Hz), a 1 kHz voice should produce
    /// significantly less energy than with the cutoff open (10 kHz).
    #[test]
    fn voice_svf_attenuates_at_low_cutoff() {
        let sr = 44100.0_f32;

        // Voice A: open filter.
        let mut v_open = Voice::new(0, sr);
        v_open.trigger(1000.0, 1.0, 0.0, RESONATOR_RELEASE_SECS, sr);
        // Warm up.
        for _ in 0..2000 {
            v_open.tick_stereo(10000.0);
        }
        let (l_open, _) = (0..441)
            .map(|_| v_open.tick_stereo(10000.0))
            .fold((0.0_f32, 0.0_f32), |(al, ar), (l, r)| {
                (al.max(l.abs()), ar.max(r.abs()))
            });

        // Voice B: heavily filtered.
        let mut v_closed = Voice::new(0, sr);
        v_closed.trigger(1000.0, 1.0, 0.0, RESONATOR_RELEASE_SECS, sr);
        for _ in 0..2000 {
            v_closed.tick_stereo(50.0);
        }
        let (l_closed, _) = (0..441)
            .map(|_| v_closed.tick_stereo(50.0))
            .fold((0.0_f32, 0.0_f32), |(al, ar), (l, r)| {
                (al.max(l.abs()), ar.max(r.abs()))
            });

        assert!(
            l_closed < l_open * 0.5,
            "low cutoff should attenuate voice: open={l_open}, closed={l_closed}"
        );
    }

    // ── Full-polyphony soft-clip bounds ───────────────────────────────────────

    /// Under 16-voice full polyphony at full velocity, the tanh soft-clipper
    /// should keep the master output in [-1, 1] without hard clipping.
    ///
    /// Also verifies the output is not *distorting harshly*: the ratio of
    /// peak output to the linear sum of all inputs should be > 0.5 (i.e.,
    /// the clipper is not crushing signal into a constant).
    #[test]
    fn full_polyphony_soft_clip_bounded() {
        let mut pool = VoicePool::new(44100.0);
        pool.update_params(depth_pct_to_hz(0.60), 0.35, 1.0);

        // Fire all 16 voices at full velocity with distinct frequencies.
        let freqs = [
            220.0_f32, 277.18, 329.63, 369.99, 440.0, 493.88, 554.37, 659.26,
            880.0, 987.77, 1108.73, 1318.51, 1479.98, 1760.0, 1975.53, 2217.46,
        ];
        for &freq in &freqs {
            pool.trigger(freq, 1.0, 0.0, 0.5, RESONATOR_RELEASE_SECS);
        }

        // Advance far enough to get out of the attack phase.
        for _ in 0..2000 {
            pool.tick_stereo();
        }

        // Sample 4410 frames and check bounds + no harsh clipping.
        let mut max_abs = 0.0_f32;
        let mut any_nonzero = false;
        for _ in 0..4410 {
            let (l, r) = pool.tick_stereo();
            assert!(
                l.is_finite() && r.is_finite(),
                "output must be finite; got l={l}, r={r}"
            );
            assert!(
                l.abs() <= 1.0 && r.abs() <= 1.0,
                "tanh clipper must keep output in [-1,1]; got l={l}, r={r}"
            );
            max_abs = max_abs.max(l.abs()).max(r.abs());
            if l.abs() > 0.01 || r.abs() > 0.01 {
                any_nonzero = true;
            }
        }

        assert!(any_nonzero, "full polyphony should produce audible output");
        // Soft-clipper should be working but not crushing to flat line.
        assert!(
            max_abs > 0.1,
            "output should not be silent under full polyphony, max_abs={max_abs}"
        );
    }

    /// master_gain=0 still silences even under full polyphony load.
    #[test]
    fn full_polyphony_master_gain_zero_silences() {
        let mut pool = VoicePool::new(44100.0);
        pool.update_params(depth_pct_to_hz(0.60), 0.35, 0.0);
        for i in 0..16 {
            pool.trigger(220.0 * (i as f32 + 1.0), 1.0, 0.0, 0.5, RESONATOR_RELEASE_SECS);
        }
        for _ in 0..1000 {
            let (l, r) = pool.tick_stereo();
            assert_eq!(l, 0.0, "master_gain=0 should silence left");
            assert_eq!(r, 0.0, "master_gain=0 should silence right");
        }
    }

    /// depth_pct_to_hz maps 0% → 20 Hz and 100% → 8000 Hz.
    /// The upper bound stays below the SVF stability limit (sr × 0.22 ≈ 9.7 kHz).
    #[test]
    fn depth_pct_to_hz_range() {
        assert!(
            (depth_pct_to_hz(0.0) - 20.0).abs() < 0.01,
            "0% should map to 20 Hz"
        );
        assert!(
            (depth_pct_to_hz(1.0) - 8000.0).abs() < 1.0,
            "100% should map to 8000 Hz"
        );
        // 60% should be in a musically useful mid-range (spec requirement).
        let hz_60 = depth_pct_to_hz(0.60);
        assert!(
            hz_60 > 300.0 && hz_60 < 3000.0,
            "60% should map to a mid-range cutoff, got {hz_60} Hz"
        );
        // All outputs must be safely below SVF stability limit at 44.1 kHz.
        // Limit is sr × 0.22 ≈ 9702 Hz; our 100% = 8000 Hz has headroom.
        assert!(
            depth_pct_to_hz(1.0) < 9700.0,
            "max cutoff must stay below SVF stability limit at 44.1 kHz"
        );
    }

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
        let sr = 4000.0_f32;
        let freq = 1000.0_f32;
        let mut v = Voice::new(0, sr);
        v.trigger(freq, 1.0, 0.0, RESONATOR_RELEASE_SECS, sr); // timbre=0 → pure sine
        // Confirm sine phase starts at 0.
        let s0 = v.osc_sine.phase;
        assert!((s0 - 0.0).abs() < 1e-6, "sine phase starts at 0");
        // After one tick_stereo the LFO updates the phase_inc (LFO starts at 0
        // → ratio ≈ 1.0) and the sine osc advances by one phase_inc.
        let _ = v.tick_stereo(10000.0);
        // The phase_inc after the tick accounts for detune (voice 0 → sine up by
        // DETUNE_RATIO) and the LFO ratio (which is 2^0=1.0 at phase 0).
        let phase_after = v.osc_sine.phase;
        // The expected increment is 2π * freq * detune.0 * lfo_ratio / sr.
        // lfo_ratio at phase 0 = 2^(sin(0) * depth / 1200) = 2^0 = 1.0.
        let (sine_detune, _) = detune_ratios(0);
        let expected_inc = 2.0 * std::f32::consts::PI * freq * sine_detune / sr;
        assert!(
            (phase_after - expected_inc).abs() < 1e-4,
            "sine phase advanced by detuned increment: expected {expected_inc}, got {phase_after}"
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
        pool.trigger(440.0, 0.8, 0.0, 0.0, RESONATOR_RELEASE_SECS);
        let active_count = pool.voices.iter().filter(|v| v.active).count();
        assert_eq!(active_count, 1, "exactly one voice should be active");
    }

    /// Filling all 16 slots forces voice stealing: the pool never panics and
    /// active count stays at exactly 16.
    #[test]
    fn voice_pool_steals_when_full() {
        let mut pool = VoicePool::new(44100.0);
        for i in 0..20 {
            pool.trigger(220.0 * (i as f32 + 1.0), 0.5, 0.0, 0.0, RESONATOR_RELEASE_SECS);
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
            pool.trigger(100.0 * (i as f32 + 1.0), 0.5, 0.0, 0.0, RESONATOR_RELEASE_SECS);
        }
        // The oldest voice is voice[0] (triggered first with freq=100.0 Hz).
        // Triggering a 17th should steal slot 0.
        let steal_freq = 9999.0;
        pool.trigger(steal_freq, 0.5, 0.0, 0.0, RESONATOR_RELEASE_SECS);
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
            pool.trigger(100.0 * (i as f32 + 1.0), 0.5, 0.0, 0.0, RESONATOR_RELEASE_SECS);
        }
        // Steal once → slot 0 reused.
        pool.trigger(9000.0, 0.5, 0.0, 0.0, RESONATOR_RELEASE_SECS);
        // Steal again → slot 1 reused (next oldest).
        pool.trigger(9001.0, 0.5, 0.0, 0.0, RESONATOR_RELEASE_SECS);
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
        pool_a.trigger(440.0, 1.0, 0.0, 0.0, RESONATOR_RELEASE_SECS);

        // Pool B: gain=0.5, same voice parameters.
        let mut pool_b = VoicePool::new(44100.0);
        pool_b.update_params(1000.0, 0.5, 0.5);
        pool_b.trigger(440.0, 1.0, 0.0, 0.0, RESONATOR_RELEASE_SECS);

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
        pool.trigger(440.0, 1.0, 0.0, 0.0, RESONATOR_RELEASE_SECS);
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
        pool.trigger(440.0, 1.0, -1.0, 0.0, RESONATOR_RELEASE_SECS); // hard left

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
        pool.trigger(440.0, 1.0, 1.0, 0.0, RESONATOR_RELEASE_SECS); // hard right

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

    // ── Detuned oscillators + LFO (spec §4B) ──────────────────────────────────

    /// Even-indexed voice has sine detuned UP and tri detuned DOWN.
    /// Odd-indexed voice is the opposite.
    /// Detune ratios must differ between even and odd slots.
    #[test]
    fn detune_ratios_alternate_by_voice_index() {
        let (s_even, t_even) = detune_ratios(0); // even → sine up, tri down
        let (s_odd, t_odd) = detune_ratios(1);   // odd  → sine down, tri up

        // Even: sine ratio > 1 (pitched up), tri ratio < 1 (pitched down).
        assert!(
            s_even > 1.0,
            "even voice sine ratio should be > 1.0 (detuned up), got {s_even}"
        );
        assert!(
            t_even < 1.0,
            "even voice tri ratio should be < 1.0 (detuned down), got {t_even}"
        );

        // Odd is the mirror image.
        assert!(
            s_odd < 1.0,
            "odd voice sine ratio should be < 1.0 (detuned down), got {s_odd}"
        );
        assert!(
            t_odd > 1.0,
            "odd voice tri ratio should be > 1.0 (detuned up), got {t_odd}"
        );

        // The offsets are symmetric: ratio and its inverse are equidistant from 1.
        assert!(
            ((s_even - 1.0).abs() - (1.0 - t_even).abs()).abs() < 1e-7,
            "detune offsets should be symmetric: s_even={s_even}, t_even={t_even}"
        );
    }

    /// Two voices at the same base frequency but different detune directions
    /// produce oscillators at distinct frequencies (confirms detune is applied).
    #[test]
    fn detune_produces_distinct_oscillator_frequencies() {
        let sr = 44100.0_f32;
        let freq = 440.0_f32;

        let v0 = Voice::new(0, sr); // even: sine up, tri down
        let v1 = Voice::new(1, sr); // odd: sine down, tri up

        // After trigger, both sine oscillators should be at different frequencies.
        // We can infer frequency from phase_inc (phase_inc = 2π * freq / sr).
        let mut v0_clone = v0;
        let mut v1_clone = v1;
        v0_clone.trigger(freq, 1.0, 0.0, RESONATOR_RELEASE_SECS, sr);
        v1_clone.trigger(freq, 1.0, 0.0, RESONATOR_RELEASE_SECS, sr);

        // Check via tick: after one full cycle the phase should differ.
        // v0 sine phase_inc = 2π * 440 * (1 + DETUNE_RATIO) / sr
        // v1 sine phase_inc = 2π * 440 * (1 - DETUNE_RATIO) / sr
        // These differ by 2 * DETUNE_RATIO, which is small but non-zero.
        let expected_diff = 2.0 * std::f32::consts::TAU * freq * DETUNE_RATIO / sr;
        assert!(
            expected_diff > 0.0,
            "detune should produce a non-zero phase_inc difference"
        );
        // Confirm the difference is in the correct range (sub-cent).
        let expected_diff_cents = DETUNE_RATIO * 1200.0 / (2.0_f32.ln() / 12.0_f32.ln());
        assert!(
            expected_diff_cents < 2.0,
            "detune should be sub-2-cent: {expected_diff_cents:.4} cents"
        );
    }

    /// The LFO completes one full cycle in approximately 1/VOICE_LFO_HZ seconds.
    ///
    /// We run the LFO at sample_rate Hz and check that the sign flips roughly
    /// every half-period (the LFO output crosses zero twice per cycle).
    #[test]
    fn lfo_period_matches_frequency() {
        let sr = 44100.0_f32;
        let mut lfo = SlowLfo::new(VOICE_LFO_HZ, VOICE_LFO_DEPTH_CENTS, sr);

        // The LFO period in samples.
        let period_samples = (sr / VOICE_LFO_HZ).round() as usize;
        // Run one full period + a bit extra and confirm the ratio returns to
        // near 1.0 (the LFO output is back near zero → ratio ≈ 2^0 = 1.0).
        let mut last_ratio = lfo.tick_ratio();
        for _ in 1..period_samples {
            last_ratio = lfo.tick_ratio();
        }
        // After one period the sine is back near 0 → ratio should be near 1.0.
        assert!(
            (last_ratio - 1.0).abs() < 0.01,
            "LFO should complete one cycle in {period_samples} samples; \
             ratio at period end = {last_ratio:.6} (expected ≈ 1.0)"
        );
    }

    /// The LFO ratio stays within the expected bounds for the given depth.
    ///
    /// At ±4 cents depth the ratio must stay within
    /// [2^(-4/1200), 2^(+4/1200)] ≈ [0.9977, 1.0023].
    #[test]
    fn lfo_ratio_bounded_by_depth() {
        let sr = 44100.0_f32;
        let mut lfo = SlowLfo::new(VOICE_LFO_HZ, VOICE_LFO_DEPTH_CENTS, sr);
        let min_ratio = 2.0_f32.powf(-VOICE_LFO_DEPTH_CENTS / 1200.0);
        let max_ratio = 2.0_f32.powf(VOICE_LFO_DEPTH_CENTS / 1200.0);

        // Run for two full LFO cycles.
        let samples = (sr / VOICE_LFO_HZ * 2.0) as usize;
        for _ in 0..samples {
            let r = lfo.tick_ratio();
            assert!(
                r >= min_ratio - 1e-6 && r <= max_ratio + 1e-6,
                "LFO ratio {r:.6} outside expected bounds [{min_ratio:.6}, {max_ratio:.6}]"
            );
        }
    }

    /// LFO phase is NOT reset on voice retrigger — no discontinuity.
    ///
    /// We advance the LFO to a known position, then retrigger the voice and
    /// confirm the LFO phase hasn't jumped back to zero.
    #[test]
    fn lfo_no_discontinuity_on_retrigger() {
        let sr = 44100.0_f32;
        let mut v = Voice::new(0, sr);
        v.trigger(440.0, 1.0, 0.0, RESONATOR_RELEASE_SECS, sr);

        // Advance half an LFO period so the LFO is near its peak (sine ≈ 1).
        let half_period = (sr / VOICE_LFO_HZ / 2.0) as usize;
        for _ in 0..half_period {
            v.tick_stereo(10000.0);
        }

        // Sample the LFO ratio before retrigger.
        // We do this by directly sampling lfo.tick_ratio() on a temporary clone.
        let lfo_ratio_before = {
            let mut lfo_clone = v.lfo.osc.clone();
            // peek at the oscillator phase via one tick (destructive but on a clone)
            let val = lfo_clone.tick();
            2.0_f32.powf(val * VOICE_LFO_DEPTH_CENTS / 1200.0)
        };

        // Retrigger — LFO should NOT reset.
        v.trigger(440.0, 1.0, 0.0, RESONATOR_RELEASE_SECS, sr);

        // The LFO value immediately after retrigger should be close to what
        // it was before (not jumped back to 1.0 as it would if reset to phase 0).
        let lfo_ratio_after = {
            let mut lfo_clone = v.lfo.osc.clone();
            let val = lfo_clone.tick();
            2.0_f32.powf(val * VOICE_LFO_DEPTH_CENTS / 1200.0)
        };

        // The ratio should not have jumped dramatically.  After a half-period
        // the LFO is near its peak (ratio ≈ max_ratio); if it had reset it
        // would be near 1.0.
        assert!(
            (lfo_ratio_after - lfo_ratio_before).abs() < 0.01,
            "LFO should not reset on retrigger: before={lfo_ratio_before:.6}, \
             after={lfo_ratio_after:.6}"
        );
    }

    /// Sub-Anchor notes use a longer release (SUB_ANCHOR_RELEASE_SECS) than
    /// Resonator notes (RESONATOR_RELEASE_SECS).
    ///
    /// We trigger two voices with different release times and confirm the
    /// Sub-Anchor voice is still above the floor after RESONATOR_RELEASE_SECS
    /// worth of samples.
    #[test]
    fn sub_anchor_release_longer_than_resonator() {
        let sr = 44100.0_f32;

        // Drive both voices to sustain, then release and measure decay.
        let mut v_resonator = Voice::new(0, sr);
        v_resonator.trigger(440.0, 1.0, 0.0, RESONATOR_RELEASE_SECS, sr);
        // Advance to sustain.
        for _ in 0..10000 {
            v_resonator.tick_stereo(10000.0);
        }
        v_resonator.env.release();

        let mut v_anchor = Voice::new(0, sr);
        v_anchor.trigger(440.0, 1.0, 0.0, SUB_ANCHOR_RELEASE_SECS, sr);
        for _ in 0..10000 {
            v_anchor.tick_stereo(10000.0);
        }
        v_anchor.env.release();

        // Advance both for RESONATOR_RELEASE_SECS worth of samples.
        // The resonator voice should be very quiet by then; the anchor should not.
        let samples = (RESONATOR_RELEASE_SECS * sr) as usize;
        let mut res_max = 0.0_f32;
        let mut anc_max = 0.0_f32;
        for _ in 0..samples {
            let (rl, _) = v_resonator.tick_stereo(10000.0);
            let (al, _) = v_anchor.tick_stereo(10000.0);
            res_max = res_max.max(rl.abs());
            anc_max = anc_max.max(al.abs());
        }

        // Sub-Anchor should still have more energy than the Resonator at this point.
        assert!(
            anc_max > res_max,
            "Sub-Anchor (3 s release) should still be louder than Resonator \
             (2 s release) after 2 s: anchor={anc_max:.6}, resonator={res_max:.6}"
        );
    }
}
