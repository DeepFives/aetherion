//! Built-in Constellation definitions (GLOSSARY: Constellation).
//!
//! A Constellation is a declarative list of node descriptors.  The loader
//! turns those descriptors into live [`Node`]s on the [`Canvas`].  No
//! imperative setup code lives here — only plain data.
//!
//! ## The three built-in constellations
//!
//! | Name              | Description (GLOSSARY)                                       |
//! |-------------------|--------------------------------------------------------------|
//! | Orbital Sonar     | One slow emitter in a ring of resonators.                    |
//! | Tidal Polyrhythm  | Three emitters at coprime beat intervals, interleaved with   |
//! |                   | resonators.                                                  |
//! | Deep Trench       | Sparse, dominated by a Sub-Anchor drone.                     |
//!
//! ## Coordinate convention
//!
//! All positions are **normalised** `(x, y)` in `[0.0, 1.0]`.  The loader
//! scales them to canvas pixels at load time, so the same definition works
//! at every window size.
//!
//! ## Keyboard shortcut
//!
//! **`P`** (Pattern) cycles through the three constellations in order and
//! replaces the canvas contents.  This key was chosen because it is
//! mnemonic ("Pattern"), unused by any existing binding (`1`/`2`/`3` node
//! kinds, `S` scale, Space pause, `C` clear, Tab HUD collapse in ticket #10).

use crate::physics::{Canvas, Node, NodeKind};

// ── Node descriptor ──────────────────────────────────────────────────────────

/// Declarative description of one node in a constellation.
///
/// Positions are normalised to `[0.0, 1.0]`.  The loader scales them to
/// canvas pixels and creates the appropriate [`Node`] variant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeDef {
    /// Node kind (Pulse Emitter, Resonator, or Sub-Anchor).
    pub kind: NodeKind,
    /// Normalised horizontal position: `0.0` = left edge, `1.0` = right edge.
    pub norm_x: f32,
    /// Normalised vertical position: `0.0` = top, `1.0` = bottom.
    pub norm_y: f32,
    /// Beat interval in seconds for Pulse Emitters.
    ///
    /// Ignored for Resonator and Sub-Anchor nodes.
    pub beat_interval: f32,
    /// Scale degree override (`0` = top/highest pitch, `9` = bottom/lowest).
    ///
    /// When `None` the degree is derived from `norm_y` (same as spawning
    /// interactively).  When `Some(d)` the constellation sets the degree
    /// explicitly for a specific harmonic role.
    pub degree_override: Option<usize>,
    /// Fixed semitone offset for the node's frequency.
    ///
    /// Applied after the degree-based frequency lookup, so Sub-Anchors can
    /// drone one to two octaves below the scale root (e.g., -12 semitones).
    /// Not affected by the scroll wheel.  `0` means no additional shift.
    pub fixed_semitone_offset: i32,
}

impl NodeDef {
    /// Create a Pulse Emitter descriptor.
    const fn emitter(norm_x: f32, norm_y: f32, beat_interval: f32) -> Self {
        Self {
            kind: NodeKind::PulseEmitter,
            norm_x,
            norm_y,
            beat_interval,
            degree_override: None,
            fixed_semitone_offset: 0,
        }
    }

    /// Create a Resonator descriptor with an explicit degree.
    const fn resonator(norm_x: f32, norm_y: f32, degree: usize) -> Self {
        Self {
            kind: NodeKind::Resonator,
            norm_x,
            norm_y,
            beat_interval: 0.0,
            degree_override: Some(degree),
            fixed_semitone_offset: 0,
        }
    }

    /// Create a Sub-Anchor descriptor.
    ///
    /// `fixed_semitone_offset` shifts the Sub-Anchor's frequency below the
    /// scale root (e.g., -12 for one octave below, -24 for two).
    const fn sub_anchor(norm_x: f32, norm_y: f32, fixed_semitone_offset: i32) -> Self {
        Self {
            kind: NodeKind::SubAnchor,
            norm_x,
            norm_y,
            beat_interval: 0.0,
            degree_override: None,
            fixed_semitone_offset,
        }
    }
}

// ── Constellation descriptor ─────────────────────────────────────────────────

/// A named, built-in starter arrangement of nodes.
#[derive(Debug, Clone, Copy)]
pub struct ConstellationDef {
    /// Human-readable name shown in the HUD (GLOSSARY: Constellation).
    pub name: &'static str,
    /// The node list.  All positions are normalised to `[0.0, 1.0]`.
    pub nodes: &'static [NodeDef],
}

// ── Orbital Sonar ─────────────────────────────────────────────────────────────
//
// One slow Pulse Emitter at the canvas centre, surrounded by a ring of
// six Resonators spread evenly around it.
//
// Beat interval: 2.5 s (within spec's 1.5–4.0 s range; "slow emitter").
//
// Resonator degrees are spread across the two-octave grid so the ring plays
// an arpeggiated chord when the wavefront sweeps through it.
//
// Ring radius ≈ 0.125 of canvas width → 160 px on 1280 px canvas.
//
// Resonator positions (angle α, radius r=0.125 in normalised x, r·(w/h)≈0.222 in y):
//   Because the canvas is 1280×720 (16:9), the ring looks circular when
//   we apply separate x and y radii:
//     rx = 0.125 (160px / 1280)
//     ry = 0.222 (160px / 720)
//
// Angles: 0°, 60°, 120°, 180°, 240°, 300°

const ORBITAL_SONAR_RX: f32 = 0.125; // 160 / 1280
const ORBITAL_SONAR_RY: f32 = 0.222; // 160 / 720

/// Helper: compute normalised (x, y) for position i of n around a ring.
const fn ring_pos(i: usize, n: usize, rx: f32, ry: f32) -> (f32, f32) {
    // cos/sin are not available as `const fn`, so we hard-code the six angles.
    // For n=6, angles are multiples of 60°.
    // cos(k*60°), sin(k*60°) for k=0..5:
    //   k=0:  cos=1.000  sin=0.000
    //   k=1:  cos=0.500  sin=0.866
    //   k=2:  cos=-0.500 sin=0.866
    //   k=3:  cos=-1.000 sin=0.000
    //   k=4:  cos=-0.500 sin=-0.866
    //   k=5:  cos=0.500  sin=-0.866
    // (sine is positive downward in screen space)
    let _ = n; // n is baked in for the six-resonator case
    let (cos, sin) = match i {
        0 => (1.000_f32, 0.000_f32),
        1 => (0.500_f32, 0.866_f32),
        2 => (-0.500_f32, 0.866_f32),
        3 => (-1.000_f32, 0.000_f32),
        4 => (-0.500_f32, -0.866_f32),
        5 => (0.500_f32, -0.866_f32),
        _ => (0.0_f32, 0.0_f32), // unreachable in practice
    };
    (0.5 + rx * cos, 0.5 + ry * sin)
}

// Resonator ring positions (pre-computed).
const RP0: (f32, f32) = ring_pos(0, 6, ORBITAL_SONAR_RX, ORBITAL_SONAR_RY);
const RP1: (f32, f32) = ring_pos(1, 6, ORBITAL_SONAR_RX, ORBITAL_SONAR_RY);
const RP2: (f32, f32) = ring_pos(2, 6, ORBITAL_SONAR_RX, ORBITAL_SONAR_RY);
const RP3: (f32, f32) = ring_pos(3, 6, ORBITAL_SONAR_RX, ORBITAL_SONAR_RY);
const RP4: (f32, f32) = ring_pos(4, 6, ORBITAL_SONAR_RX, ORBITAL_SONAR_RY);
const RP5: (f32, f32) = ring_pos(5, 6, ORBITAL_SONAR_RX, ORBITAL_SONAR_RY);

/// Orbital Sonar node list.
///
/// One slow emitter at centre + six resonators in a ring with spread degrees.
///
/// Degree layout (spread across two octaves):
///   index 0 → degree 1 (high)
///   index 1 → degree 3
///   index 2 → degree 5 (mid)
///   index 3 → degree 7
///   index 4 → degree 8
///   index 5 → degree 2
static ORBITAL_SONAR_NODES: &[NodeDef] = &[
    // Central emitter — 2.5 s beat interval.
    NodeDef::emitter(0.5, 0.5, 2.5),
    // Six resonators at ascending degrees (spread harmonic voicing).
    NodeDef::resonator(RP0.0, RP0.1, 1),
    NodeDef::resonator(RP1.0, RP1.1, 3),
    NodeDef::resonator(RP2.0, RP2.1, 5),
    NodeDef::resonator(RP3.0, RP3.1, 7),
    NodeDef::resonator(RP4.0, RP4.1, 8),
    NodeDef::resonator(RP5.0, RP5.1, 2),
];

/// **Orbital Sonar** — the default constellation (index 0).
///
/// One slow emitter surrounded by a ring of resonators that catch its ripple.
/// The simplest, most meditative pattern.
pub const ORBITAL_SONAR: ConstellationDef = ConstellationDef {
    name: "Orbital Sonar",
    nodes: ORBITAL_SONAR_NODES,
};

// ── Tidal Polyrhythm ──────────────────────────────────────────────────────────
//
// Three Pulse Emitters at **coprime** beat intervals so their pulses drift in
// and out of phase, creating an evolving polyrhythmic texture.
//
// Coprime intervals (GCD=1 for each pair): 2 s, 3 s, 5 s.
//   gcd(2,3)=1 ✓   gcd(2,5)=1 ✓   gcd(3,5)=1 ✓
//
// Six Resonators are interleaved between the three emitter zones.
//
// Emitter layout: triangle, inset from canvas edges.
//   Top-left quadrant, top-right quadrant, bottom-centre.
//
// Resonator layout: scattered across the remaining canvas area.

/// Tidal Polyrhythm node list.
///
/// Three emitters with coprime intervals (2s, 3s, 5s) drive a network of
/// six resonators spread across the canvas.
static TIDAL_POLYRHYTHM_NODES: &[NodeDef] = &[
    // ── Emitters (coprime beat intervals) ──
    // Top-left: 2 s beat interval — the fastest pulse.
    NodeDef::emitter(0.25, 0.28, 2.0),
    // Top-right: 3 s beat interval — medium.
    NodeDef::emitter(0.75, 0.28, 3.0),
    // Bottom-centre: 5 s beat interval — the slowest.
    NodeDef::emitter(0.50, 0.72, 5.0),

    // ── Resonators (interleaved in the triangle gaps) ──
    // Upper band, spread across x.
    NodeDef::resonator(0.15, 0.50, 1),
    NodeDef::resonator(0.50, 0.20, 4),
    NodeDef::resonator(0.85, 0.50, 7),
    // Lower band.
    NodeDef::resonator(0.30, 0.65, 2),
    NodeDef::resonator(0.70, 0.65, 6),
    NodeDef::resonator(0.50, 0.85, 9),
];

/// **Tidal Polyrhythm** — index 1.
///
/// Three emitters at coprime intervals (2s, 3s, 5s) produce overlapping
/// polyrhythmic ripple patterns.  Six resonators catch the cross-fire.
pub const TIDAL_POLYRHYTHM: ConstellationDef = ConstellationDef {
    name: "Tidal Polyrhythm",
    nodes: TIDAL_POLYRHYTHM_NODES,
};

// ── Deep Trench ───────────────────────────────────────────────────────────────
//
// Sparse arrangement dominated by a Sub-Anchor drone in the lower half.
// Two slow emitters send occasional pulses; a small cluster of resonators
// near the top provides sporadic harmonic activity.
//
// Sub-Anchor at lower-centre, pitched -12 semitones below scale root (drone).
// Two emitters at slow intervals (3.5 s, 4.0 s) for rare, contemplative pulses.
// Three resonators in the upper region for thin harmonic shimmer.

/// Deep Trench node list.
///
/// Sparse and low.  Dominated by a Sub-Anchor drone that only sounds when a
/// fresh high-energy ripple reaches it.  Two slow emitters, three resonators.
static DEEP_TRENCH_NODES: &[NodeDef] = &[
    // Sub-Anchor drone — lower-centre, one octave below scale root.
    NodeDef::sub_anchor(0.50, 0.75, -12),

    // Two slow emitters in the upper half.
    NodeDef::emitter(0.25, 0.30, 3.5),
    NodeDef::emitter(0.75, 0.30, 4.0),

    // Three resonators near the top — high degrees for thin shimmer.
    NodeDef::resonator(0.20, 0.15, 0),
    NodeDef::resonator(0.50, 0.12, 2),
    NodeDef::resonator(0.80, 0.15, 1),
];

/// **Deep Trench** — index 2.
///
/// A sparse, low-register arrangement.  The Sub-Anchor drones when a strong
/// ripple reaches it; rare emitter pulses occasionally activate the resonators
/// above.  Requires patient listening.
pub const DEEP_TRENCH: ConstellationDef = ConstellationDef {
    name: "Deep Trench",
    nodes: DEEP_TRENCH_NODES,
};

// ── Cycle order ───────────────────────────────────────────────────────────────

/// All three constellations in cycle order: Orbital Sonar → Tidal Polyrhythm →
/// Deep Trench → (wraps back to Orbital Sonar).
///
/// Orbital Sonar is first so it loads at startup.
pub const ALL_CONSTELLATIONS: &[ConstellationDef] = &[
    ORBITAL_SONAR,
    TIDAL_POLYRHYTHM,
    DEEP_TRENCH,
];

// ── Loader ───────────────────────────────────────────────────────────────────

/// Replace the canvas contents with a constellation.
///
/// All existing nodes and ripples are **cleared immediately** (no fade), then
/// the constellation's node list is instantiated at scaled canvas coordinates.
///
/// ## Degree resolution
///
/// * If the `NodeDef` has `degree_override: Some(d)`, that degree is used
///   directly.
/// * Otherwise the degree is derived from `norm_y` as it is during interactive
///   placement (`y_to_degree(norm_y)`).
///
/// ## Pitch offset
///
/// The `pitch_offset_semitones` field is applied directly to the new node.
///
/// ## Beat intervals
///
/// Every Pulse Emitter's `time_until_emit` starts at `0.0` so the
/// constellation fires its first ripples immediately (spec: "makes sound
/// immediately on launch").
pub fn load_constellation(canvas: &mut Canvas, def: &ConstellationDef) {
    canvas.nodes.clear();
    canvas.ripples.clear();
    canvas.clear_fade_remaining = 0.0;

    for node_def in def.nodes {
        let px = node_def.norm_x * canvas.width;
        let py = node_def.norm_y * canvas.height;

        let mut node = match node_def.kind {
            NodeKind::PulseEmitter => Node::new_emitter(px, py, node_def.beat_interval, canvas.height),
            NodeKind::Resonator => Node::new_resonator(px, py, canvas.height),
            NodeKind::SubAnchor => Node::new_sub_anchor(px, py, canvas.height),
        };

        // Apply degree override if specified.
        if let Some(d) = node_def.degree_override {
            node.degree = d.min(crate::physics::scale::SCALE_DEGREES - 1);
        }

        // Apply fixed semitone offset (e.g., Sub-Anchor drone one octave below).
        node.fixed_semitone_offset = node_def.fixed_semitone_offset;

        canvas.nodes.push(node);
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::physics::{Canvas, NodeKind};

    // ── Structural validity ───────────────────────────────────────────────────

    /// All node positions are within the normalised [0, 1] range.
    #[test]
    fn all_constellations_nodes_within_bounds() {
        for cdef in ALL_CONSTELLATIONS {
            for (i, node) in cdef.nodes.iter().enumerate() {
                assert!(
                    node.norm_x >= 0.0 && node.norm_x <= 1.0,
                    "constellation '{}' node {i}: norm_x={} out of [0,1]",
                    cdef.name,
                    node.norm_x
                );
                assert!(
                    node.norm_y >= 0.0 && node.norm_y <= 1.0,
                    "constellation '{}' node {i}: norm_y={} out of [0,1]",
                    cdef.name,
                    node.norm_y
                );
            }
        }
    }

    /// All constellations have at least one node.
    #[test]
    fn all_constellations_non_empty() {
        for cdef in ALL_CONSTELLATIONS {
            assert!(
                !cdef.nodes.is_empty(),
                "constellation '{}' must have at least one node",
                cdef.name
            );
        }
    }

    // ── Orbital Sonar ─────────────────────────────────────────────────────────

    /// Orbital Sonar has exactly 1 emitter and 6 resonators (7 nodes total).
    #[test]
    fn orbital_sonar_node_count_and_kinds() {
        let emitters = ORBITAL_SONAR
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::PulseEmitter)
            .count();
        let resonators = ORBITAL_SONAR
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Resonator)
            .count();
        assert_eq!(emitters, 1, "Orbital Sonar must have exactly 1 emitter");
        assert_eq!(resonators, 6, "Orbital Sonar must have exactly 6 resonators");
        assert_eq!(ORBITAL_SONAR.nodes.len(), 7);
    }

    /// Orbital Sonar emitter is at the centre (norm_x ≈ 0.5, norm_y ≈ 0.5).
    #[test]
    fn orbital_sonar_emitter_is_at_centre() {
        let emitter = ORBITAL_SONAR
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::PulseEmitter)
            .expect("Orbital Sonar must have an emitter");
        assert!(
            (emitter.norm_x - 0.5).abs() < 0.01,
            "emitter norm_x should be ~0.5, got {}",
            emitter.norm_x
        );
        assert!(
            (emitter.norm_y - 0.5).abs() < 0.01,
            "emitter norm_y should be ~0.5, got {}",
            emitter.norm_y
        );
    }

    // ── Tidal Polyrhythm ──────────────────────────────────────────────────────

    /// Tidal Polyrhythm has exactly 3 emitters.
    #[test]
    fn tidal_polyrhythm_has_three_emitters() {
        let count = TIDAL_POLYRHYTHM
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::PulseEmitter)
            .count();
        assert_eq!(count, 3, "Tidal Polyrhythm must have exactly 3 emitters");
    }

    /// Tidal Polyrhythm emitter intervals are pairwise coprime.
    ///
    /// Coprime = GCD(a, b) = 1 for every pair of (integer) beat intervals.
    /// The spec intervals are 2, 3, 5 (all prime → trivially coprime with each other).
    #[test]
    fn tidal_polyrhythm_intervals_are_coprime() {
        let intervals: Vec<u32> = TIDAL_POLYRHYTHM
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::PulseEmitter)
            // Round to nearest integer for GCD computation; spec uses exact integers.
            .map(|n| n.beat_interval.round() as u32)
            .collect();

        assert_eq!(intervals.len(), 3, "need 3 emitter intervals");

        for i in 0..intervals.len() {
            for j in (i + 1)..intervals.len() {
                let g = gcd(intervals[i], intervals[j]);
                assert_eq!(
                    g,
                    1,
                    "intervals {} and {} are not coprime (GCD={})",
                    intervals[i],
                    intervals[j],
                    g
                );
            }
        }
    }

    // ── Deep Trench ───────────────────────────────────────────────────────────

    /// Deep Trench contains at least one Sub-Anchor.
    #[test]
    fn deep_trench_contains_sub_anchor() {
        let count = DEEP_TRENCH
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::SubAnchor)
            .count();
        assert!(count >= 1, "Deep Trench must have at least one Sub-Anchor");
    }

    /// Deep Trench Sub-Anchor is in the lower half of the canvas.
    #[test]
    fn deep_trench_sub_anchor_is_in_lower_half() {
        let anchors: Vec<_> = DEEP_TRENCH
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::SubAnchor)
            .collect();
        for a in &anchors {
            assert!(
                a.norm_y > 0.5,
                "Deep Trench Sub-Anchor should be in the lower half: norm_y={}",
                a.norm_y
            );
        }
    }

    // ── Cycle order ───────────────────────────────────────────────────────────

    /// ALL_CONSTELLATIONS has exactly 3 entries.
    #[test]
    fn all_constellations_has_three_entries() {
        assert_eq!(ALL_CONSTELLATIONS.len(), 3);
    }

    /// Orbital Sonar is first (default on launch).
    #[test]
    fn orbital_sonar_is_first() {
        assert_eq!(ALL_CONSTELLATIONS[0].name, "Orbital Sonar");
    }

    /// Cycle order: Orbital Sonar → Tidal Polyrhythm → Deep Trench.
    #[test]
    fn all_constellations_cycle_order() {
        assert_eq!(ALL_CONSTELLATIONS[0].name, "Orbital Sonar");
        assert_eq!(ALL_CONSTELLATIONS[1].name, "Tidal Polyrhythm");
        assert_eq!(ALL_CONSTELLATIONS[2].name, "Deep Trench");
    }

    /// Index wraps from last back to first (wraparound semantics for `P` key).
    #[test]
    fn constellation_cycle_wraps_around() {
        let last_idx = ALL_CONSTELLATIONS.len() - 1;
        let next = (last_idx + 1) % ALL_CONSTELLATIONS.len();
        assert_eq!(next, 0, "cycling past last should wrap to index 0");
        assert_eq!(ALL_CONSTELLATIONS[next].name, "Orbital Sonar");
    }

    // ── Loader ────────────────────────────────────────────────────────────────

    /// load_constellation spawns the right number of nodes.
    #[test]
    fn load_constellation_spawns_correct_node_count() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        for cdef in ALL_CONSTELLATIONS {
            load_constellation(&mut canvas, cdef);
            assert_eq!(
                canvas.nodes.len(),
                cdef.nodes.len(),
                "constellation '{}': canvas should have {} nodes",
                cdef.name,
                cdef.nodes.len()
            );
        }
    }

    /// load_constellation clears existing nodes before loading.
    #[test]
    fn load_constellation_clears_existing_nodes() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        // Pre-populate with some nodes.
        canvas.nodes.push(Node::new_resonator(100.0, 100.0, 720.0));
        canvas.nodes.push(Node::new_resonator(200.0, 200.0, 720.0));

        load_constellation(&mut canvas, &ORBITAL_SONAR);

        assert_eq!(
            canvas.nodes.len(),
            ORBITAL_SONAR.nodes.len(),
            "pre-existing nodes must be replaced, not appended to"
        );
    }

    /// load_constellation clears existing ripples.
    #[test]
    fn load_constellation_clears_existing_ripples() {
        use crate::physics::Ripple;
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas
            .ripples
            .push(Ripple::new_primary(640.0, 360.0, 0.5));

        load_constellation(&mut canvas, &ORBITAL_SONAR);

        assert!(
            canvas.ripples.is_empty(),
            "ripples must be cleared when loading a constellation"
        );
    }

    /// Loaded nodes have the correct kinds in the right order.
    #[test]
    fn load_constellation_nodes_have_correct_kinds() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        load_constellation(&mut canvas, &TIDAL_POLYRHYTHM);

        for (i, (node, def)) in canvas
            .nodes
            .iter()
            .zip(TIDAL_POLYRHYTHM.nodes.iter())
            .enumerate()
        {
            assert_eq!(
                node.kind,
                def.kind,
                "Tidal Polyrhythm node {i}: expected {:?}, got {:?}",
                def.kind,
                node.kind
            );
        }
    }

    /// Loaded node positions are within canvas bounds.
    #[test]
    fn load_constellation_positions_within_canvas() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        for cdef in ALL_CONSTELLATIONS {
            load_constellation(&mut canvas, cdef);
            for (i, node) in canvas.nodes.iter().enumerate() {
                assert!(
                    node.x >= 0.0 && node.x <= canvas.width,
                    "constellation '{}' node {i}: x={} out of canvas",
                    cdef.name,
                    node.x
                );
                assert!(
                    node.y >= 0.0 && node.y <= canvas.height,
                    "constellation '{}' node {i}: y={} out of canvas",
                    cdef.name,
                    node.y
                );
            }
        }
    }

    /// Degree override is applied: resonators in Orbital Sonar carry the
    /// explicitly-set degree, not the default y-derived one.
    #[test]
    fn load_constellation_applies_degree_override() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        load_constellation(&mut canvas, &ORBITAL_SONAR);

        // The first resonator in ORBITAL_SONAR_NODES has degree_override = Some(1).
        let first_resonator_node = canvas
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::Resonator)
            .expect("Orbital Sonar must have resonators");

        // Find the matching NodeDef (first resonator in the list).
        let first_resonator_def = ORBITAL_SONAR
            .nodes
            .iter()
            .find(|nd| nd.kind == NodeKind::Resonator)
            .expect("ORBITAL_SONAR_NODES must have a resonator def");

        if let Some(expected_degree) = first_resonator_def.degree_override {
            assert_eq!(
                first_resonator_node.degree,
                expected_degree,
                "degree override must be applied: expected degree {expected_degree}, \
                 got {}",
                first_resonator_node.degree
            );
        }
    }

    /// Deep Trench Sub-Anchor has the correct fixed semitone offset (-12 semitones).
    #[test]
    fn deep_trench_sub_anchor_has_correct_pitch_offset() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        load_constellation(&mut canvas, &DEEP_TRENCH);

        let anchor = canvas
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::SubAnchor)
            .expect("Deep Trench must have a Sub-Anchor");

        assert_eq!(
            anchor.fixed_semitone_offset,
            -12,
            "Deep Trench Sub-Anchor should drone at -12 semitones (one octave below root)"
        );
    }

    /// Loading Orbital Sonar produces emitters with beat_interval = 2.5 s.
    #[test]
    fn orbital_sonar_emitter_has_correct_beat_interval() {
        use crate::physics::NodeState;
        let mut canvas = Canvas::new(1280.0, 720.0);
        load_constellation(&mut canvas, &ORBITAL_SONAR);

        let emitter = canvas
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::PulseEmitter)
            .expect("Orbital Sonar must have an emitter");

        match &emitter.state {
            NodeState::Emitter { beat_interval, .. } => {
                assert!(
                    (*beat_interval - 2.5).abs() < 0.01,
                    "Orbital Sonar emitter beat interval should be 2.5 s, got {beat_interval}"
                );
            }
            _ => panic!("expected Emitter state"),
        }
    }

    /// After loading, the emitter fires within its beat interval (integration test).
    #[test]
    fn loaded_orbital_sonar_emitter_fires_within_beat_interval() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        load_constellation(&mut canvas, &ORBITAL_SONAR);

        let dt = 0.016_f32;
        let steps = (3.0_f32 / dt) as usize; // 3 seconds
        for _ in 0..steps {
            canvas.update(dt);
        }
        assert!(
            !canvas.ripples.is_empty(),
            "Orbital Sonar emitter should have produced ripples within 3 seconds"
        );
    }

    // ── Helper ────────────────────────────────────────────────────────────────

    fn gcd(mut a: u32, mut b: u32) -> u32 {
        while b != 0 {
            let t = b;
            b = a % b;
            a = t;
        }
        a
    }
}
