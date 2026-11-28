//! Musical scale quantization for Aetherion.
//!
//! All Resonator pitches quantize to the active scale.  Ticket #7 delivers
//! all four named scales; D Minor Pentatonic remains the default.
//!
//! ## Design
//!
//! A node's **assigned degree** is computed once at spawn time from vertical
//! position (`y_to_degree`).  The degree index is *scale-independent*: it is
//! simply a bucket in a 10-slot two-octave grid.  The actual frequency is
//! derived on demand from (degree, active_scale) so that changing the active
//! scale *requantizes every existing node* without touching their stored state.
//!
//! ### Seam with ticket #6 (per-node pitch offset)
//!
//! The scroll-wheel offset is not stored here; it lives on the node struct
//! itself as `pitch_offset_degrees` (in scale degrees, clamped so the
//! effective degree stays in `[0, SCALE_DEGREES-1]`).  Sub-Anchors may
//! additionally carry `fixed_semitone_offset` (e.g. −12 to drone one octave
//! below the scale root), which is applied after the degree lookup:
//!
//! ```ignore
//! // actual implementation (Node::assigned_freq):
//! let eff_degree  = (node.degree as i32 + node.pitch_offset_degrees)
//!                       .clamp(0, SCALE_DEGREES as i32 - 1) as usize;
//! let base_freq   = degree_to_freq(eff_degree, active_scale);
//! let final_freq  = semitone_to_freq(base_freq, node.fixed_semitone_offset);
//! ```

// ── Scale definitions ─────────────────────────────────────────────────────────

/// A named musical scale: semitone offsets above the root, covering two octaves.
///
/// Each scale provides exactly 10 degrees (5 notes × 2 octaves) so the
/// degree-index space is uniform across all scales and canvas positions map
/// to consistent buckets regardless of which scale is active.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    /// Short human-readable label for HUD display (e.g. `"D Min Pent"`).
    pub name: &'static str,
    /// Semitone offsets above `root_hz`, two octaves, exactly 10 entries.
    pub semitones: &'static [i32],
    /// Root frequency in Hz.
    pub root_hz: f32,
}

// ── D Minor Pentatonic (default) ──────────────────────────────────────────────

/// D Minor Pentatonic intervals in semitones above D, covering two octaves.
///
/// D Minor Pentatonic: D, F, G, A, C (degrees 0,3,5,7,10 relative to D).
/// Two octaves: 0, 3, 5, 7, 10, 12, 15, 17, 19, 22.
/// Root: D3 = 146.832 Hz (MIDI 50; A4=440 at MIDI 69, offset −19 semitones).
pub const D_MINOR_PENTATONIC_SEMITONES: &[i32] = &[0, 3, 5, 7, 10, 12, 15, 17, 19, 22];

/// Root frequency: D3 = 146.832 Hz.
///
/// D3 is MIDI note 50.  The standard reference is A4 = 440 Hz (MIDI 69).
/// D3 offset from A4 = 50 - 69 = -19 semitones.
/// f = 440 * 2^(-19/12) ≈ 146.832 Hz.
pub const D3_HZ: f32 = 146.832;

/// The D Minor Pentatonic scale (default on startup, GLOSSARY "Scale").
pub const SCALE_D_MINOR_PENTATONIC: Scale = Scale {
    name: "D Min Pent",
    semitones: D_MINOR_PENTATONIC_SEMITONES,
    root_hz: D3_HZ,
};

// ── C Lydian ─────────────────────────────────────────────────────────────────

/// C Lydian intervals in semitones above C, covering two octaves.
///
/// Lydian mode: C, D, E, F#, G, A, B (seven notes).
/// We pick 5 characteristically Lydian pitches per octave for a 10-note table:
/// root (0), major second (2), major third (4), augmented fourth (6),
/// major seventh (11) — giving a dreamy, raised-fourth flavour.
/// Pattern: 0, 2, 4, 6, 11 | +12 → 12, 14, 16, 18, 23.
///
/// Root: C3 = 130.813 Hz (MIDI 48; A4=440 at MIDI 69, offset −21 semitones).
/// f = 440 × 2^(−21/12) ≈ 130.813 Hz.
pub const C_LYDIAN_SEMITONES: &[i32] = &[0, 2, 4, 6, 11, 12, 14, 16, 18, 23];

/// Root frequency: C3 = 130.813 Hz.
pub const C3_HZ: f32 = 130.813;

/// The C Lydian scale (spec §4B: "dreamy/space").
pub const SCALE_C_LYDIAN: Scale = Scale {
    name: "C Lydian",
    semitones: C_LYDIAN_SEMITONES,
    root_hz: C3_HZ,
};

// ── F# Hirajoshi ─────────────────────────────────────────────────────────────

/// F# Hirajoshi intervals in semitones above F#, covering two octaves.
///
/// Hirajoshi (traditional Japanese pentatonic): root, major 2nd, minor 3rd,
/// perfect 5th, minor 6th — semitones: 0, 2, 3, 7, 8.
/// Two octaves: 0, 2, 3, 7, 8, 12, 14, 15, 19, 20.
///
/// Root: F#3 = 185.000 Hz (MIDI 54; A4=440 at MIDI 69, offset −15 semitones).
/// f = 440 × 2^(−15/12) ≈ 185.000 Hz.
pub const F_SHARP_HIRAJOSHI_SEMITONES: &[i32] = &[0, 2, 3, 7, 8, 12, 14, 15, 19, 20];

/// Root frequency: F#3 ≈ 185.000 Hz.
pub const F_SHARP_3_HZ: f32 = 185.000;

/// The F# Hirajoshi scale (spec §4B: "glassy/water").
pub const SCALE_F_SHARP_HIRAJOSHI: Scale = Scale {
    name: "F# Hirajoshi",
    semitones: F_SHARP_HIRAJOSHI_SEMITONES,
    root_hz: F_SHARP_3_HZ,
};

// ── A Dorian ──────────────────────────────────────────────────────────────────

/// A Dorian intervals in semitones above A, covering two octaves.
///
/// Dorian mode: root, major 2nd, minor 3rd, perfect 4th, perfect 5th,
/// major 6th, minor 7th — a minor mode with a raised (major) sixth.
/// We pick 5 Dorian pitches per octave: root (0), major 2nd (2),
/// perfect 4th (5), perfect 5th (7), major 6th (9).
/// Two octaves: 0, 2, 5, 7, 9, 12, 14, 17, 19, 21.
///
/// Root: A3 = 220.000 Hz (MIDI 57; A4=440 at MIDI 69, offset −12 semitones).
/// f = 440 × 2^(−12/12) = 220.000 Hz exactly.
pub const A_DORIAN_SEMITONES: &[i32] = &[0, 2, 5, 7, 9, 12, 14, 17, 19, 21];

/// Root frequency: A3 = 220.000 Hz.
pub const A3_HZ: f32 = 220.000;

/// The A Dorian scale (spec §4B).
pub const SCALE_A_DORIAN: Scale = Scale {
    name: "A Dorian",
    semitones: A_DORIAN_SEMITONES,
    root_hz: A3_HZ,
};

// ── Scale cycle order ─────────────────────────────────────────────────────────

/// All four scales in cycle order: D Min Pent → C Lydian → F# Hirajoshi →
/// A Dorian → (wraps back to D Min Pent).
///
/// D Minor Pentatonic is first so it is the default at index 0.
pub const ALL_SCALES: &[Scale] = &[
    SCALE_D_MINOR_PENTATONIC,
    SCALE_C_LYDIAN,
    SCALE_F_SHARP_HIRAJOSHI,
    SCALE_A_DORIAN,
];

// ── Degree quantization ───────────────────────────────────────────────────────

/// Number of degrees in every scale (5 notes × 2 octaves).
pub const SCALE_DEGREES: usize = 10;

/// Map a normalised canvas Y position to a degree index (0 = highest pitch,
/// `SCALE_DEGREES − 1` = lowest pitch).
///
/// The degree is **scale-independent**: it encodes a position in the
/// two-octave grid.  Pass it to `degree_to_freq` together with an active
/// `Scale` to get the final Hz value.
///
/// # Arguments
/// * `norm_y` — normalised vertical position in `[0.0, 1.0]`.
///   `0.0` = top of canvas (highest pitch);
///   `1.0` = bottom of canvas (lowest pitch).
///
/// # Returns
/// An index in `[0, SCALE_DEGREES − 1]`.
pub fn y_to_degree(norm_y: f32) -> usize {
    let clamped = norm_y.clamp(0.0, 1.0);
    // Map [0,1] → [0, SCALE_DEGREES-1] and round to nearest integer.
    let degree_f = clamped * (SCALE_DEGREES as f32 - 1.0);
    let degree = degree_f.round() as usize;
    degree.min(SCALE_DEGREES - 1)
}

/// Derive frequency in Hz from a degree index and an active scale.
///
/// Degree 0 is the **highest** pitch (top of canvas); degree
/// `SCALE_DEGREES − 1` is the lowest pitch (bottom of canvas).
/// The semitone table is indexed in ascending order (index 0 = root = lowest
/// pitch), so we reverse: semitone_index = `(SCALE_DEGREES − 1) − degree`.
///
/// # Panics
/// Never panics — `degree` is always clamped to a valid index.
pub fn degree_to_freq(degree: usize, scale: &Scale) -> f32 {
    debug_assert_eq!(
        scale.semitones.len(),
        SCALE_DEGREES,
        "scale semitone table must have exactly {SCALE_DEGREES} entries"
    );
    let clamped = degree.min(SCALE_DEGREES - 1);
    // Invert: degree 0 (top of canvas) → highest semitone index.
    let semitone_idx = (SCALE_DEGREES - 1) - clamped;
    let semitones = scale.semitones[semitone_idx];
    semitone_to_freq(scale.root_hz, semitones)
}

// ── Legacy single-scale API (retained for backward compatibility) ─────────────

/// Map a normalised canvas Y position to a frequency in Hz, quantized to
/// D Minor Pentatonic.
///
/// # Deprecated usage
/// New code should use `y_to_degree` + `degree_to_freq` with an active
/// `Scale`.  This wrapper is kept so existing tests remain valid; binary
/// callers have all migrated to the two-step API.
#[allow(dead_code)]
pub fn y_to_freq(norm_y: f32) -> f32 {
    let degree = y_to_degree(norm_y);
    degree_to_freq(degree, &SCALE_D_MINOR_PENTATONIC)
}

// ── Shared primitive ──────────────────────────────────────────────────────────

/// Compute frequency from a root frequency and a semitone offset.
///
/// `freq = root * 2^(semitones/12)`
#[inline]
pub fn semitone_to_freq(root_hz: f32, semitones: i32) -> f32 {
    root_hz * 2.0_f32.powf(semitones as f32 / 12.0)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── D Minor Pentatonic table ──────────────────────────────────────────────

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
    /// D Minor Pentatonic pattern: 0,3,5,7,10 — repeat +12 → 12,15,17,19,22.
    #[test]
    fn d_minor_pentatonic_last_degree_is_22_semitones() {
        assert_eq!(D_MINOR_PENTATONIC_SEMITONES[9], 22);
    }

    /// All intervals follow the D Minor Pentatonic pattern.
    #[test]
    fn d_minor_pentatonic_intervals_are_correct() {
        let expected = [0i32, 3, 5, 7, 10, 12, 15, 17, 19, 22];
        assert_eq!(D_MINOR_PENTATONIC_SEMITONES, &expected);
    }

    // ── C Lydian table ────────────────────────────────────────────────────────

    /// C Lydian table has exactly 10 entries.
    #[test]
    fn c_lydian_has_ten_degrees() {
        assert_eq!(C_LYDIAN_SEMITONES.len(), SCALE_DEGREES);
    }

    /// C Lydian first degree is 0 (root).
    #[test]
    fn c_lydian_starts_at_root() {
        assert_eq!(C_LYDIAN_SEMITONES[0], 0);
    }

    /// C Lydian includes the augmented fourth (6 semitones) in the first octave.
    #[test]
    fn c_lydian_has_augmented_fourth() {
        assert!(
            C_LYDIAN_SEMITONES[..5].contains(&6),
            "C Lydian first octave must contain the raised 4th (6 semitones)"
        );
    }

    /// C Lydian intervals are correct.
    #[test]
    fn c_lydian_intervals_are_correct() {
        let expected = [0i32, 2, 4, 6, 11, 12, 14, 16, 18, 23];
        assert_eq!(C_LYDIAN_SEMITONES, &expected);
    }

    // ── F# Hirajoshi table ────────────────────────────────────────────────────

    /// F# Hirajoshi table has exactly 10 entries.
    #[test]
    fn f_sharp_hirajoshi_has_ten_degrees() {
        assert_eq!(F_SHARP_HIRAJOSHI_SEMITONES.len(), SCALE_DEGREES);
    }

    /// F# Hirajoshi starts at 0 (root).
    #[test]
    fn f_sharp_hirajoshi_starts_at_root() {
        assert_eq!(F_SHARP_HIRAJOSHI_SEMITONES[0], 0);
    }

    /// Hirajoshi first octave: 0, 2, 3, 7, 8 — the characteristic minor-2nd
    /// and minor-6th intervals.
    #[test]
    fn f_sharp_hirajoshi_intervals_are_correct() {
        let expected = [0i32, 2, 3, 7, 8, 12, 14, 15, 19, 20];
        assert_eq!(F_SHARP_HIRAJOSHI_SEMITONES, &expected);
    }

    // ── A Dorian table ────────────────────────────────────────────────────────

    /// A Dorian table has exactly 10 entries.
    #[test]
    fn a_dorian_has_ten_degrees() {
        assert_eq!(A_DORIAN_SEMITONES.len(), SCALE_DEGREES);
    }

    /// A Dorian starts at 0 (root).
    #[test]
    fn a_dorian_starts_at_root() {
        assert_eq!(A_DORIAN_SEMITONES[0], 0);
    }

    /// A Dorian first octave includes major 6th (9 semitones) — the defining
    /// Dorian characteristic.
    #[test]
    fn a_dorian_has_major_sixth() {
        assert!(
            A_DORIAN_SEMITONES[..5].contains(&9),
            "A Dorian first octave must contain the major 6th (9 semitones)"
        );
    }

    /// A Dorian intervals are correct.
    #[test]
    fn a_dorian_intervals_are_correct() {
        let expected = [0i32, 2, 5, 7, 9, 12, 14, 17, 19, 21];
        assert_eq!(A_DORIAN_SEMITONES, &expected);
    }

    // ── ALL_SCALES cycle order ────────────────────────────────────────────────

    /// ALL_SCALES contains exactly four scales.
    #[test]
    fn all_scales_has_four_entries() {
        assert_eq!(ALL_SCALES.len(), 4);
    }

    /// D Minor Pentatonic is first (default at startup, GLOSSARY "Scale").
    #[test]
    fn all_scales_default_is_d_minor_pentatonic() {
        assert_eq!(ALL_SCALES[0], SCALE_D_MINOR_PENTATONIC);
    }

    /// The cycle order is D Min Pent → C Lydian → F# Hirajoshi → A Dorian.
    #[test]
    fn all_scales_cycle_order() {
        assert_eq!(ALL_SCALES[0], SCALE_D_MINOR_PENTATONIC);
        assert_eq!(ALL_SCALES[1], SCALE_C_LYDIAN);
        assert_eq!(ALL_SCALES[2], SCALE_F_SHARP_HIRAJOSHI);
        assert_eq!(ALL_SCALES[3], SCALE_A_DORIAN);
    }

    // ── y_to_degree ───────────────────────────────────────────────────────────

    /// norm_y=0.0 (top) maps to degree 0 (highest pitch bucket).
    #[test]
    fn y_to_degree_top_is_zero() {
        assert_eq!(y_to_degree(0.0), 0);
    }

    /// norm_y=1.0 (bottom) maps to degree SCALE_DEGREES-1 (lowest pitch bucket).
    #[test]
    fn y_to_degree_bottom_is_max() {
        assert_eq!(y_to_degree(1.0), SCALE_DEGREES - 1);
    }

    /// y_to_degree is monotonically non-decreasing (higher y → higher or equal degree).
    #[test]
    fn y_to_degree_is_monotone() {
        let ys: Vec<f32> = (0..=100).map(|i| i as f32 / 100.0).collect();
        for pair in ys.windows(2) {
            assert!(
                y_to_degree(pair[0]) <= y_to_degree(pair[1]),
                "y_to_degree should be non-decreasing: y={:.2}→{}, y={:.2}→{}",
                pair[0],
                y_to_degree(pair[0]),
                pair[1],
                y_to_degree(pair[1]),
            );
        }
    }

    // ── degree_to_freq per scale ──────────────────────────────────────────────

    /// degree_to_freq: degree 0 (top) gives the HIGHEST frequency.
    /// degree SCALE_DEGREES-1 (bottom) gives the LOWEST (root).
    #[test]
    fn degree_to_freq_top_is_higher_than_bottom() {
        for scale in ALL_SCALES {
            let top_freq = degree_to_freq(0, scale);
            let bottom_freq = degree_to_freq(SCALE_DEGREES - 1, scale);
            assert!(
                top_freq > bottom_freq,
                "scale '{}': degree 0 ({:.1} Hz) should be higher than degree {} ({:.1} Hz)",
                scale.name,
                top_freq,
                SCALE_DEGREES - 1,
                bottom_freq
            );
        }
    }

    /// degree_to_freq: bottom degree returns the root frequency.
    #[test]
    fn degree_to_freq_bottom_is_root() {
        for scale in ALL_SCALES {
            let bottom_freq = degree_to_freq(SCALE_DEGREES - 1, scale);
            assert!(
                (bottom_freq - scale.root_hz).abs() < 0.5,
                "scale '{}': degree {} should be root {:.1} Hz, got {:.1} Hz",
                scale.name,
                SCALE_DEGREES - 1,
                scale.root_hz,
                bottom_freq
            );
        }
    }

    /// degree_to_freq: frequencies are monotonically non-increasing with degree.
    #[test]
    fn degree_to_freq_is_monotone_decreasing() {
        for scale in ALL_SCALES {
            for d in 0..(SCALE_DEGREES - 1) {
                let f1 = degree_to_freq(d, scale);
                let f2 = degree_to_freq(d + 1, scale);
                assert!(
                    f1 >= f2 - 0.001,
                    "scale '{}': degree {} ({:.1} Hz) should be >= degree {} ({:.1} Hz)",
                    scale.name,
                    d,
                    f1,
                    d + 1,
                    f2
                );
            }
        }
    }

    /// D Minor Pentatonic: degree 0 → D5 ≈ 587.3 Hz.
    ///
    /// D3 (146.832) × 2^(22/12) ≈ 587.3 Hz.
    #[test]
    fn d_minor_pentatonic_degree_0_is_d5() {
        let freq = degree_to_freq(0, &SCALE_D_MINOR_PENTATONIC);
        let expected = semitone_to_freq(D3_HZ, 22); // 22 semitones above D3 = D5
        assert!(
            (freq - expected).abs() < 1.0,
            "D Min Pent degree 0 should be D5 ≈ {expected:.1} Hz, got {freq:.1} Hz"
        );
    }

    /// C Lydian: degree SCALE_DEGREES-1 → C3 ≈ 130.813 Hz.
    #[test]
    fn c_lydian_bottom_degree_is_c3() {
        let freq = degree_to_freq(SCALE_DEGREES - 1, &SCALE_C_LYDIAN);
        assert!(
            (freq - C3_HZ).abs() < 0.5,
            "C Lydian bottom degree should be C3 ≈ {C3_HZ:.1} Hz, got {freq:.1} Hz"
        );
    }

    /// F# Hirajoshi: degree SCALE_DEGREES-1 → F#3 ≈ 185.000 Hz.
    #[test]
    fn f_sharp_hirajoshi_bottom_degree_is_f_sharp_3() {
        let freq = degree_to_freq(SCALE_DEGREES - 1, &SCALE_F_SHARP_HIRAJOSHI);
        assert!(
            (freq - F_SHARP_3_HZ).abs() < 0.5,
            "F# Hirajoshi bottom degree should be F#3 ≈ {F_SHARP_3_HZ:.1} Hz, got {freq:.1} Hz"
        );
    }

    /// A Dorian: degree SCALE_DEGREES-1 → A3 = 220.000 Hz.
    #[test]
    fn a_dorian_bottom_degree_is_a3() {
        let freq = degree_to_freq(SCALE_DEGREES - 1, &SCALE_A_DORIAN);
        assert!(
            (freq - A3_HZ).abs() < 0.5,
            "A Dorian bottom degree should be A3 = {A3_HZ:.1} Hz, got {freq:.1} Hz"
        );
    }

    // ── Requantization on scale switch ────────────────────────────────────────

    /// Same degree, different scale → different frequency (requantization works).
    #[test]
    fn requantization_same_degree_different_scale_gives_different_freq() {
        let degree = 3;
        let f1 = degree_to_freq(degree, &SCALE_D_MINOR_PENTATONIC);
        let f2 = degree_to_freq(degree, &SCALE_C_LYDIAN);
        assert!(
            (f1 - f2).abs() > 1.0,
            "degree {degree}: D Min Pent ({f1:.1} Hz) and C Lydian ({f2:.1} Hz) \
             should differ (requantization produces different pitch)"
        );
    }

    /// Switching scale then back to original restores the same frequency.
    #[test]
    fn requantization_round_trip_restores_frequency() {
        let degree = 5;
        let original = degree_to_freq(degree, &SCALE_D_MINOR_PENTATONIC);
        let _mid = degree_to_freq(degree, &SCALE_A_DORIAN);
        let restored = degree_to_freq(degree, &SCALE_D_MINOR_PENTATONIC);
        assert!(
            (original - restored).abs() < 0.001,
            "round-trip: original {original:.3} Hz != restored {restored:.3} Hz"
        );
    }

    // ── semitone_to_freq ──────────────────────────────────────────────────────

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
    #[test]
    fn semitone_to_freq_perfect_fifth() {
        let f = semitone_to_freq(220.0, 7);
        assert!(
            (f - 329.628).abs() < 0.1,
            "P5 above 220 Hz should be ~329.6 Hz, got {f}"
        );
    }

    // ── y_to_freq (backward-compat wrapper) ──────────────────────────────────

    /// Top of canvas (norm_y=0.0) maps to the highest pitch.
    #[test]
    fn y_to_freq_top_is_highest_pitch() {
        let top = y_to_freq(0.0);
        let bottom = y_to_freq(1.0);
        assert!(top > bottom, "top of canvas should be higher pitch than bottom");

        // Spot-check: top should be near D5 ≈ 587.3 Hz.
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
            "mid-canvas pitch should be between root and highest: \
             bottom={bottom:.1}, mid={mid:.1}, top={top:.1}"
        );
    }

    /// All output frequencies must be in the D Minor Pentatonic scale.
    #[test]
    fn y_to_freq_always_on_scale() {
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
                "y_to_freq should be non-increasing: \
                 y={:.2}→{:.1}Hz, y={:.2}→{:.1}Hz",
                pair[0],
                f1,
                pair[1],
                f2
            );
        }
    }
}
