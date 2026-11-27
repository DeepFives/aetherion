//! Musical scale quantization for Aetherion.
//!
//! All Resonator pitches quantize to the active scale.  Ticket #5 scope:
//! D Minor Pentatonic only (the default from the GLOSSARY "Scale" entry).
//!
//! The spec says: "higher on canvas = higher degree" with "roughly two octaves"
//! of range, quantized to D Minor Pentatonic.  Vertical position is provided
//! as a normalised value in [0.0, 1.0] where 0.0 is the top of the canvas
//! (highest pitch) and 1.0 is the bottom (lowest pitch).

/// D Minor Pentatonic intervals in semitones above D, covering two octaves.
///
/// D Minor Pentatonic: D, F, G, A, C (degrees 0,2,3,5,7 in diatonic terms).
/// Intervals above D: 0, 3, 5, 7, 10, 12, 15, 17, 19, 22 semitones
/// (the pattern repeats at the octave).
///
/// Two octaves gives 10 pitches (5 per octave × 2), rooted at D3 (146.83 Hz)
/// so the range spans D3–C5, comfortably in the mid-to-upper register.
pub const D_MINOR_PENTATONIC_SEMITONES: &[i32] = &[0, 3, 5, 7, 10, 12, 15, 17, 19, 22];

/// Root frequency: D3 = 146.832 Hz.
///
/// D3 is MIDI note 50.  The standard reference is A4 = 440 Hz (MIDI 69).
/// D3 offset from A4 = 50 - 69 = -19 semitones.
/// f = 440 * 2^(-19/12) ≈ 146.832 Hz.
pub const D3_HZ: f32 = 146.832;

/// Map a normalised canvas Y position to a frequency in Hz, quantized to
/// D Minor Pentatonic.
///
/// # Arguments
/// * `norm_y` — normalised vertical position in `[0.0, 1.0]`.
///   `0.0` = top of canvas (highest pitch);
///   `1.0` = bottom of canvas (lowest pitch).
///
/// Returns the frequency in Hz for the nearest D Minor Pentatonic degree.
///
/// # Design
/// The 10-note table spans two octaves.  We map `norm_y` linearly to a
/// degree index in `[0, 9]` (flipped: low y → high index → high pitch).
pub fn y_to_freq(norm_y: f32) -> f32 {
    let clamped = norm_y.clamp(0.0, 1.0);
    // Invert: top of canvas (norm_y=0) → highest degree index.
    let scale_len = D_MINOR_PENTATONIC_SEMITONES.len() as f32;
    // degree_f in [0.0, scale_len) — 0.0 at top (highest pitch).
    let degree_f = clamped * (scale_len - 1.0);
    // Round to nearest integer degree.
    let degree = degree_f.round() as usize;
    let degree = degree.min(D_MINOR_PENTATONIC_SEMITONES.len() - 1);

    // Higher y_norm → lower degree index → higher pitch (canvas: top=high).
    // degree 0 = highest pitch (top of canvas), degree 9 = lowest (bottom).
    let semitone_above_root =
        D_MINOR_PENTATONIC_SEMITONES[D_MINOR_PENTATONIC_SEMITONES.len() - 1 - degree];

    semitone_to_freq(D3_HZ, semitone_above_root)
}

/// Compute frequency from a root frequency and a semitone offset.
///
/// `freq = root * 2^(semitones/12)`
#[inline]
pub fn semitone_to_freq(root_hz: f32, semitones: i32) -> f32 {
    root_hz * 2.0_f32.powf(semitones as f32 / 12.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── D Minor Pentatonic interval table ────────────────────────────────────

    /// The table must have exactly 10 entries (5 notes × 2 octaves).
    #[test]
    fn d_minor_pentatonic_has_ten_degrees() {
        assert_eq!(
            D_MINOR_PENTATONIC_SEMITONES.len(),
            10,
            "two octaves of D Minor Pentatonic = 10 degrees"
        );
    }

    /// First degree (index 0) is unison (0 semitones above root).
    #[test]
    fn d_minor_pentatonic_starts_at_root() {
        assert_eq!(D_MINOR_PENTATONIC_SEMITONES[0], 0);
    }

    /// Last degree (index 9) is two octaves minus a minor second = 22 semitones.
    ///
    /// D Minor Pentatonic pattern (semitones): 0,3,5,7,10 — repeat +12 →
    /// 12,15,17,19,22.  So index 9 = 22 semitones.
    #[test]
    fn d_minor_pentatonic_last_degree_is_22_semitones() {
        assert_eq!(D_MINOR_PENTATONIC_SEMITONES[9], 22);
    }

    /// All intervals follow the D Minor Pentatonic pattern: 3,2,2,3,2 (semi)
    /// repeating each octave.
    #[test]
    fn d_minor_pentatonic_intervals_are_correct() {
        // Per octave: steps are 3, 2, 2, 3 (wrapping back), 2 to reach octave.
        // Semitone positions: 0, 3, 5, 7, 10 | 12, 15, 17, 19, 22
        let expected = [0i32, 3, 5, 7, 10, 12, 15, 17, 19, 22];
        assert_eq!(D_MINOR_PENTATONIC_SEMITONES, &expected);
    }

    // ── semitone_to_freq ─────────────────────────────────────────────────────

    /// Unison (0 semitones) returns the root unchanged.
    #[test]
    fn semitone_to_freq_unison() {
        let f = semitone_to_freq(440.0, 0);
        assert!((f - 440.0).abs() < 1e-3, "unison should return root: got {f}");
    }

    /// Octave (12 semitones) doubles the frequency.
    #[test]
    fn semitone_to_freq_octave_doubles() {
        let f = semitone_to_freq(220.0, 12);
        assert!((f - 440.0).abs() < 1e-3, "octave should double freq: got {f}");
    }

    /// Perfect fifth (7 semitones) is 220 × 2^(7/12) ≈ 329.628 Hz.
    ///
    /// Ground truth: 220 × 2^(7/12) = 220 × 1.49831 ≈ 329.628 Hz.
    #[test]
    fn semitone_to_freq_perfect_fifth() {
        let f = semitone_to_freq(220.0, 7);
        assert!(
            (f - 329.628).abs() < 0.1,
            "P5 above 220 Hz should be ~329.6 Hz, got {f}"
        );
    }

    // ── y_to_freq ────────────────────────────────────────────────────────────

    /// Top of canvas (norm_y=0.0) maps to the highest pitch.
    /// Highest degree in the two-octave table = index 9 = 22 semitones.
    /// Expected: D3 × 2^(22/12) ≈ 587.3 Hz (D5).
    #[test]
    fn y_to_freq_top_is_highest_pitch() {
        let top = y_to_freq(0.0);
        let bottom = y_to_freq(1.0);
        assert!(top > bottom, "top of canvas should be higher pitch than bottom");

        // Spot-check: top should be near D5 ≈ 587.3 Hz.
        // D3 (146.832) × 2^(22/12) = 146.832 × 3.9966 ≈ 587.0
        let d5 = semitone_to_freq(D3_HZ, 22);
        assert!(
            (top - d5).abs() < 1.0,
            "top should be D5 ≈ {d5:.1} Hz, got {top:.1} Hz"
        );
    }

    /// Bottom of canvas (norm_y=1.0) maps to the lowest pitch (D3 root).
    #[test]
    fn y_to_freq_bottom_is_root() {
        let f = y_to_freq(1.0);
        assert!(
            (f - D3_HZ).abs() < 1.0,
            "bottom of canvas should be D3 ≈ {D3_HZ:.1} Hz, got {f:.1} Hz"
        );
    }

    /// Mid canvas (norm_y=0.5) maps to a pitch between root and highest.
    #[test]
    fn y_to_freq_mid_is_between_extremes() {
        let top = y_to_freq(0.0);
        let mid = y_to_freq(0.5);
        let bottom = y_to_freq(1.0);
        assert!(
            mid > bottom && mid < top,
            "mid-canvas pitch should be between root and highest: bottom={bottom:.1}, mid={mid:.1}, top={top:.1}"
        );
    }

    /// All output frequencies must be in the D Minor Pentatonic scale.
    ///
    /// Spot-checks a range of y positions and asserts each frequency matches
    /// one of the 10 expected scale degrees (within floating-point tolerance).
    #[test]
    fn y_to_freq_always_on_scale() {
        // Build the set of valid frequencies from the table.
        let valid_freqs: Vec<f32> = D_MINOR_PENTATONIC_SEMITONES
            .iter()
            .map(|&s| semitone_to_freq(D3_HZ, s))
            .collect();

        for i in 0..=20 {
            let norm_y = i as f32 / 20.0;
            let f = y_to_freq(norm_y);
            let on_scale = valid_freqs.iter().any(|&v| (f - v).abs() < 0.5);
            assert!(
                on_scale,
                "y={norm_y:.2} → freq {f:.1} Hz is not in D Minor Pentatonic"
            );
        }
    }

    /// y_to_freq is monotonically non-increasing: higher y → lower or equal freq.
    #[test]
    fn y_to_freq_is_monotone_decreasing() {
        let ys: Vec<f32> = (0..=100).map(|i| i as f32 / 100.0).collect();
        for pair in ys.windows(2) {
            let f1 = y_to_freq(pair[0]);
            let f2 = y_to_freq(pair[1]);
            assert!(
                f1 >= f2 - 0.001,
                "y_to_freq should be non-increasing: y={:.2}→{:.1}Hz, y={:.2}→{:.1}Hz",
                pair[0],
                f1,
                pair[1],
                f2
            );
        }
    }
}
