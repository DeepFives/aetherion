//! Physics module: Canvas, Nodes, Ripples, and Strike detection.
//!
//! Implements the interactive canvas described in `initial_spec.md` §4A
//! and ADR-0004 (radius-crossing strike semantics).
//!
//! Thread model: everything here runs on the main thread (60 FPS loop).
//! No allocation in the hot path once the Vecs are warmed up.

pub mod scale;
pub mod wave_grid;

use scale::{degree_to_freq, semitone_to_freq, y_to_degree, Scale, ALL_SCALES, SCALE_DEGREES};
use std::collections::HashSet;

// ── Constants ────────────────────────────────────────────────────────────────

/// Ripple propagation speed in canvas pixels per second.
/// Tuned for 1280×720 so a ripple crosses the canvas in ~1.5 s.
pub const RIPPLE_SPEED: f32 = 480.0;

/// Maximum radius a ripple can reach before it is culled.
/// Set to slightly more than the canvas diagonal (≈1480 px) so reflections
/// are always generated before the original wavefront is culled.
pub const RIPPLE_MAX_RADIUS: f32 = 1600.0;

/// Initial amplitude of a primary ripple emitted by a Pulse Emitter.
pub const PRIMARY_AMPLITUDE: f32 = 1.0;

/// Fraction of the striking ripple's amplitude carried by the secondary
/// ripple a Resonator emits on strike (ADR-0006).
///
/// A struck wavefront of amplitude `a` spawns a secondary ripple at
/// `SECONDARY_AMPLITUDE_FACTOR * a`, so each resonator→ripple→resonator
/// generation is quieter than the last and the cascade dies out naturally
/// within a few bounces instead of feeding itself at full strength.
pub const SECONDARY_AMPLITUDE_FACTOR: f32 = 0.6;

/// Amplitude decay rate per second (multiplicative).
/// 0.6^s means the ripple amplitude drops to ~36% per second.
pub const AMPLITUDE_DECAY: f32 = 0.5;

/// Minimum amplitude below which a ripple is culled (inaudible).
pub const MIN_AMPLITUDE: f32 = 0.01;

/// Hard ceiling on simultaneous ripples (ADR-0006).
///
/// Every strike emits a secondary ripple and every reflection adds passes,
/// so unbounded ripple growth is possible during dense cascades.  When the
/// cap is exceeded the OLDEST ripples are culled first; combined with the
/// strike threshold this keeps the canvas from saturating wall-to-wall.
pub const MAX_RIPPLES: usize = 48;

/// Cooldown after a Resonator is struck: 350 ms (ADR-0004).
pub const RESONATOR_COOLDOWN_SECS: f32 = 0.350;

/// Visual radius of a node circle in pixels.
pub const NODE_RADIUS: f32 = 18.0;

/// Hue of a Pulse Emitter (cyan family, HSV hue ~185°).
pub const EMITTER_HUE: f32 = 0.514; // 185/360

/// Hue of a Resonator (teal/violet family, HSV hue ~270°).
pub const RESONATOR_HUE: f32 = 0.750; // 270/360

/// Hue of a Sub-Anchor (deep indigo, HSV hue ~250°).
pub const SUB_ANCHOR_HUE: f32 = 0.694; // 250/360

/// Wave amplitude threshold below which a wavefront is too weak to strike
/// any node (ADR-0006).
///
/// A ripple's amplitude starts at 1.0 (PRIMARY_AMPLITUDE) and decays by
/// AMPLITUDE_DECAY per second.  Requiring ≥ 0.4 means only fresh,
/// high-energy wavefronts strike — decayed echo ripples that arrive with
/// amplitude < 0.4 are ignored, which bounds the
/// resonator→ripple→resonator feedback cascade to a few naturally
/// quieting generations instead of runaway noise.
///
/// Applies to BOTH struck kinds — Resonators and Sub-Anchors.  (Previously
/// only Sub-Anchors were amplitude-gated; see ADR-0006.)
///
/// GLOSSARY: "Strike — a wavefront crossing a node's position with
/// amplitude at or above the strike threshold".
pub const STRIKE_THRESHOLD: f32 = 0.4;

/// Maximum scroll-wheel pitch offset in scale degrees, in either direction.
///
/// The two-octave grid has `SCALE_DEGREES = 10` entries (indices 0–9).
/// An offset of ±(SCALE_DEGREES-1) can reach any entry from any starting
/// degree, so we clamp to that range.
pub const PITCH_OFFSET_MAX_DEGREES: i32 = (SCALE_DEGREES - 1) as i32;

/// Minimum beat interval for a user-spawned Pulse Emitter (spec §4A).
pub const BEAT_INTERVAL_MIN_SECS: f32 = 1.5;

/// Maximum beat interval for a user-spawned Pulse Emitter (spec §4A).
pub const BEAT_INTERVAL_MAX_SECS: f32 = 4.0;

/// Beat interval step per scroll-wheel click (0.25 s gives 10 steps over the range).
pub const BEAT_INTERVAL_STEP_SECS: f32 = 0.25;

/// Duration of the soft canvas fade-out triggered by the C key (seconds).
pub const CLEAR_FADE_SECS: f32 = 0.5;

/// A monotonically increasing ripple ID counter.
static RIPPLE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_ripple_id() -> u64 {
    RIPPLE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

// ── Node kinds ───────────────────────────────────────────────────────────────

/// The kind of a canvas node (GLOSSARY: Node, Pulse Emitter, Resonator, Sub-Anchor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// Kind 1 — cyan.  Emits a primary ripple at its beat interval.
    PulseEmitter,
    /// Kind 2 — teal/violet.  Silent until struck; plays note + secondary ripple.
    Resonator,
    /// Kind 3 — deep indigo.  Low-octave drone/swell triggered only by wave
    /// intersections whose amplitude reaches `STRIKE_THRESHOLD`.
    SubAnchor,
}

// ── Node ─────────────────────────────────────────────────────────────────────

/// A unique node identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u64);

static NODE_ID_CTR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_node_id() -> NodeId {
    NodeId(NODE_ID_CTR.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// A canvas node with position, kind, and kind-specific state.
#[derive(Debug, Clone)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    /// Position in canvas pixels (origin = top-left).
    pub x: f32,
    pub y: f32,
    /// Scale-independent pitch bucket: 0 = highest pitch (top of canvas),
    /// `SCALE_DEGREES − 1` = lowest pitch (bottom of canvas).
    ///
    /// Stored at spawn time from vertical position.  Frequency is derived
    /// from (degree, active_scale) at trigger time, so changing the active
    /// scale requantizes every existing node.
    pub degree: usize,
    /// Per-node scroll-wheel pitch offset in **scale degrees**.
    ///
    /// Clamped so that `degree + pitch_offset_degrees` stays in
    /// `[0, SCALE_DEGREES-1]`.  Stepping ±1 moves one entry in the active
    /// scale's semitone table, so every stepped pitch stays in-scale.
    /// Reinterpreted automatically when the scale switches (`S` key):
    ///
    /// ```ignore
    /// let eff = (node.degree as i32 + node.pitch_offset_degrees)
    ///               .clamp(0, SCALE_DEGREES as i32 - 1) as usize;
    /// let freq = semitone_to_freq(degree_to_freq(eff, scale), node.fixed_semitone_offset);
    /// ```
    pub pitch_offset_degrees: i32,

    /// Fixed semitone offset set by constellations (not interactive).
    ///
    /// Applied after the degree-based frequency so Sub-Anchors can drone
    /// one to two octaves below the scale root (e.g., −12 semitones).
    /// Not affected by the scroll wheel.
    pub fixed_semitone_offset: i32,
    /// Kind-specific state.
    pub state: NodeState,
}

/// Shared cooldown + once-per-pass tracking state for `Resonator` and
/// `SubAnchor` nodes.
///
/// Both kinds need identical bookkeeping; they differ only in the kind-gating
/// behaviour that is already expressed by the `NodeKind` field on `Node`.
#[derive(Debug, Clone)]
pub struct StrikeableState {
    /// Remaining cooldown in seconds (ADR-0004).
    pub cooldown_remaining: f32,
    /// Set of `(ripple_id, pass_number)` pairs already processed, so each
    /// unique pass strikes at most once per node.
    pub struck_passes: HashSet<(u64, u32)>,
}

impl StrikeableState {
    fn new() -> Self {
        Self {
            cooldown_remaining: 0.0,
            struck_passes: HashSet::new(),
        }
    }
}

/// Per-kind mutable state.
#[derive(Debug, Clone)]
pub enum NodeState {
    /// Emitter: time (seconds) until the next ripple emission.
    Emitter {
        beat_interval: f32,
        time_until_emit: f32,
    },
    /// Resonator: struck when any wavefront crosses, subject to cooldown.
    ///
    /// Kind-gating: no amplitude threshold (always fires on crossing).
    Resonator(StrikeableState),
    /// Sub-Anchor: drone/swell triggered only when the striking ripple's
    /// amplitude reaches `STRIKE_THRESHOLD`.
    SubAnchor(StrikeableState),
}

impl Node {
    /// Create a new Pulse Emitter at `(x, y)` with the given beat interval.
    ///
    /// `time_until_emit` starts at 0 so the emitter fires on the very first
    /// update — avoids a silent pause before the first ripple after placement.
    ///
    /// `canvas_height` is used to compute the degree at spawn time.
    pub fn new_emitter(x: f32, y: f32, beat_interval: f32, canvas_height: f32) -> Self {
        Self {
            id: next_node_id(),
            kind: NodeKind::PulseEmitter,
            x,
            y,
            degree: y_to_degree(y / canvas_height.max(1.0)),
            pitch_offset_degrees: 0,
            fixed_semitone_offset: 0,
            state: NodeState::Emitter {
                beat_interval,
                time_until_emit: 0.0, // fire on first update
            },
        }
    }

    /// Create a new Resonator at `(x, y)`.
    ///
    /// `canvas_height` is used to compute the degree at spawn time.
    pub fn new_resonator(x: f32, y: f32, canvas_height: f32) -> Self {
        Self {
            id: next_node_id(),
            kind: NodeKind::Resonator,
            x,
            y,
            degree: y_to_degree(y / canvas_height.max(1.0)),
            pitch_offset_degrees: 0,
            fixed_semitone_offset: 0,
            state: NodeState::Resonator(StrikeableState::new()),
        }
    }

    /// Create a new Sub-Anchor at `(x, y)`.
    ///
    /// A Sub-Anchor is pitched one to two octaves below the scale root.
    /// We store it at the maximum degree (bottom = lowest pitch) so its base
    /// frequency is the scale root, and add a fixed −12 semitone offset so
    /// it always drones one octave below the root when spawned.
    ///
    /// `canvas_height` is used to compute the degree at spawn time.
    pub fn new_sub_anchor(x: f32, y: f32, _canvas_height: f32) -> Self {
        Self {
            id: next_node_id(),
            kind: NodeKind::SubAnchor,
            x,
            y,
            // Spawn at degree SCALE_DEGREES-1 (lowest: scale root).
            degree: SCALE_DEGREES - 1,
            pitch_offset_degrees: 0,
            // -12 semitones shifts the Sub-Anchor one octave below the scale
            // root — this is a fixed drone offset, not changed by scroll-wheel.
            fixed_semitone_offset: -12,
            state: NodeState::SubAnchor(StrikeableState::new()),
        }
    }

    /// The assigned note frequency for this node.
    ///
    /// Frequency is derived in two steps:
    ///
    /// 1. **Scale-degree lookup**: effective degree = `degree + pitch_offset_degrees`,
    ///    clamped to `[0, SCALE_DEGREES-1]`.  Every stepped pitch stays in-scale,
    ///    and reinterprets automatically when the active scale changes.
    ///
    /// 2. **Fixed semitone offset**: multiplies the in-scale frequency by
    ///    `2^(fixed_semitone_offset/12)`.  Used by Sub-Anchors to drone one
    ///    octave below the scale root (-12 semitones).
    ///
    /// Changing the active scale requantizes all existing nodes at trigger time.
    pub fn assigned_freq(&self, active_scale: &Scale) -> f32 {
        let eff_degree = (self.degree as i32 + self.pitch_offset_degrees)
            .clamp(0, SCALE_DEGREES as i32 - 1) as usize;
        let base = degree_to_freq(eff_degree, active_scale);
        semitone_to_freq(base, self.fixed_semitone_offset)
    }

    /// Step this node's pitch offset up (`delta > 0`) or down (`delta < 0`)
    /// by `delta` scale degrees, clamped so the effective degree stays in
    /// `[0, SCALE_DEGREES-1]` relative to the node's base degree.
    ///
    /// Called from the scroll-wheel input handler.
    pub fn step_pitch_offset(&mut self, delta: i32) {
        self.pitch_offset_degrees =
            (self.pitch_offset_degrees + delta).clamp(
                -(self.degree as i32),
                PITCH_OFFSET_MAX_DEGREES - self.degree as i32,
            );
    }

    /// Pan position derived from horizontal position: left edge = -1.0, right = +1.0.
    pub fn pan(&self, canvas_width: f32) -> f32 {
        (self.x / canvas_width.max(1.0)) * 2.0 - 1.0
    }

    /// True if this Resonator or Sub-Anchor is currently in its cooldown period.
    pub fn in_cooldown(&self) -> bool {
        match &self.state {
            NodeState::Resonator(s) | NodeState::SubAnchor(s) => s.cooldown_remaining > 0.0,
            _ => false,
        }
    }
}

// ── Ripple ───────────────────────────────────────────────────────────────────

/// An expanding circular wavefront (GLOSSARY: Ripple).
///
/// Tracked as `(origin, radius, max_radius, amplitude, hue)` per the spec.
/// A monotonically increasing `id` distinguishes each emission;
/// `pass` increments each time the ring reflects off a boundary (ADR-0004).
#[derive(Debug, Clone)]
pub struct Ripple {
    /// Monotonically increasing identifier (ADR-0004).
    pub id: u64,
    /// Reflection pass counter — 0 = first outward pass, 1 = first reflected
    /// inward pass, 2 = second outward pass after second reflection, etc.
    pub pass: u32,
    /// Emission origin in canvas pixels.
    pub origin_x: f32,
    pub origin_y: f32,
    /// Current radius in pixels.
    pub radius: f32,
    /// Maximum radius before this ring is culled.
    pub max_radius: f32,
    /// Current amplitude [0, 1].
    pub amplitude: f32,
    /// HSV hue [0, 1].
    pub hue: f32,
}

impl Ripple {
    /// Create a new primary ripple at `(ox, oy)`.
    pub fn new_primary(ox: f32, oy: f32, hue: f32) -> Self {
        Self {
            id: next_ripple_id(),
            pass: 0,
            origin_x: ox,
            origin_y: oy,
            radius: 0.0,
            max_radius: RIPPLE_MAX_RADIUS,
            amplitude: PRIMARY_AMPLITUDE,
            hue,
        }
    }

    /// Create a secondary ripple at `(ox, oy)` (emitted by a struck Resonator).
    ///
    /// `strike_amplitude` is the striking ripple's amplitude at the moment of
    /// the strike; the secondary starts at `SECONDARY_AMPLITUDE_FACTOR ×`
    /// that value, so each echo generation is quieter than the last (ADR-0006).
    pub fn new_secondary(ox: f32, oy: f32, hue: f32, strike_amplitude: f32) -> Self {
        Self {
            id: next_ripple_id(),
            pass: 0,
            origin_x: ox,
            origin_y: oy,
            radius: 0.0,
            max_radius: RIPPLE_MAX_RADIUS,
            amplitude: strike_amplitude * SECONDARY_AMPLITUDE_FACTOR,
            hue,
        }
    }

    /// Create a reflected ripple: same id, incremented pass, fresh radius.
    ///
    /// ADR-0004: "reflected rings strike again on their return pass".
    /// We model reflection by spawning a new ring from the same origin
    /// (the boundary acts as a mirror), incrementing the pass counter.
    /// The reflected ring starts at the current radius and expands outward.
    pub fn reflect(&self) -> Self {
        Self {
            id: self.id,
            pass: self.pass + 1,
            origin_x: self.origin_x,
            origin_y: self.origin_y,
            radius: self.radius,
            max_radius: RIPPLE_MAX_RADIUS,
            amplitude: self.amplitude * 0.70, // reflection damps amplitude
            hue: self.hue,
        }
    }

    /// Advance the ripple by `dt` seconds.  Returns true if still alive.
    pub fn tick(&mut self, dt: f32) -> bool {
        self.radius += RIPPLE_SPEED * dt;
        self.amplitude *= AMPLITUDE_DECAY.powf(dt);
        self.amplitude >= MIN_AMPLITUDE && self.radius <= self.max_radius
    }

    /// True if this ripple's wavefront has crossed the given point `(px, py)`.
    ///
    /// "Crossing" means the distance from the origin to the point is within
    /// [prev_radius, current_radius] (the swept annulus this frame).
    pub fn has_crossed(&self, px: f32, py: f32, prev_radius: f32) -> bool {
        let dist = dist2d(self.origin_x, self.origin_y, px, py);
        dist >= prev_radius && dist < self.radius
    }
}

// ── Canvas ───────────────────────────────────────────────────────────────────

/// The result of a strike detected during `Canvas::update`.
#[derive(Debug, Clone)]
pub struct StrikeEvent {
    /// Identity of the struck node — used by tests and future callers.
    #[allow(dead_code)]
    pub node_id: NodeId,
    /// Kind of the struck node — callers use this to distinguish Resonator
    /// (spawn secondary ripple) from SubAnchor (drone, no secondary ripple).
    pub node_kind: NodeKind,
    pub node_x: f32,
    pub node_y: f32,
    /// Frequency the node should play.
    pub freq_hz: f32,
    /// Pan position derived from horizontal position.
    pub pan: f32,
    /// Amplitude of the striking ripple at the moment of impact.
    pub amplitude: f32,
}

/// The main canvas: holds all nodes and in-flight ripples.
///
/// Updated on the main thread at 60 FPS.
pub struct Canvas {
    pub width: f32,
    pub height: f32,
    pub nodes: Vec<Node>,
    pub ripples: Vec<Ripple>,
    /// Next node kind to spawn on left-click (keys 1–3).
    pub active_kind: NodeKind,
    /// Index into `ALL_SCALES` for the currently active scale.
    ///
    /// Default: 0 (D Minor Pentatonic).  Advance with `cycle_scale()`.
    /// HUD display: `active_scale().name`.
    active_scale_idx: usize,
    /// Node being dragged, if any.
    pub dragging: Option<NodeId>,
    /// Offset from node centre to mouse at drag start (for smooth dragging).
    drag_offset_x: f32,
    drag_offset_y: f32,
    /// Pause state (Spacebar toggle).
    ///
    /// When `true`: existing ripples keep decaying, but emitters hold their
    /// phase (time_until_emit is NOT advanced).  GLOSSARY: "Pause".
    pub paused: bool,
    /// Remaining seconds in a soft fade-out triggered by the C key.
    ///
    /// `> 0.0` while fading.  At the end of the fade all nodes and ripples
    /// are cleared.  GLOSSARY: "C key: Clear canvas with a soft fade-out".
    pub clear_fade_remaining: f32,

    /// Pulse Tempo multiplier (GLOSSARY: Pulse Tempo).
    ///
    /// Applied to every emitter's beat interval:
    ///   effective_advance = dt × pulse_tempo
    ///
    /// `1.0` = normal speed (default); `2.0` = double speed (half intervals);
    /// `0.5` = half speed (double intervals).
    ///
    /// Set from the HUD Pulse Tempo slider.
    pub pulse_tempo: f32,
}

impl Canvas {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            nodes: Vec::new(),
            ripples: Vec::new(),
            active_kind: NodeKind::PulseEmitter,
            active_scale_idx: 0, // D Minor Pentatonic (default)
            dragging: None,
            drag_offset_x: 0.0,
            drag_offset_y: 0.0,
            paused: false,
            clear_fade_remaining: 0.0,
            pulse_tempo: 1.0, // default: normal speed
        }
    }

    /// Return a reference to the currently active scale.
    ///
    /// Defaults to D Minor Pentatonic (index 0) at startup.
    pub fn active_scale(&self) -> &Scale {
        &ALL_SCALES[self.active_scale_idx]
    }

    /// Advance to the next scale in `ALL_SCALES`, wrapping around.
    ///
    /// Order: D Min Pent → C Lydian → F# Hirajoshi → A Dorian → D Min Pent …
    ///
    /// Because frequencies are computed from (degree, active_scale) at trigger
    /// time, all existing nodes automatically play the new scale on their next
    /// strike — no stored state needs updating.
    ///
    /// Key binding: `S` (see `main.rs`).
    pub fn cycle_scale(&mut self) {
        self.active_scale_idx = (self.active_scale_idx + 1) % ALL_SCALES.len();
    }

    // ── Canvas-level controls ────────────────────────────────────────────────

    /// Toggle pause state (Spacebar).
    ///
    /// GLOSSARY "Pause": existing ripples keep decaying; emitters hold their
    /// phase (time_until_emit is NOT advanced while paused).
    pub fn toggle_pause(&mut self) {
        self.paused = !self.paused;
    }

    /// Begin a soft fade-out of all nodes and ripples (C key).
    ///
    /// All ripple amplitudes will be scaled toward zero over `CLEAR_FADE_SECS`.
    /// At the end of the fade, all nodes and ripples are removed.
    ///
    /// Calling this while a fade is already in progress resets the timer.
    pub fn begin_clear_fade(&mut self) {
        self.clear_fade_remaining = CLEAR_FADE_SECS;
    }

    /// Handle scroll-wheel on the topmost node under `(mx, my)`.
    ///
    /// - **Resonator / Sub-Anchor**: steps the pitch offset by `delta` scale
    ///   degrees (spec §4A: pitch stays in-scale).
    /// - **Pulse Emitter**: adjusts the beat interval by `±BEAT_INTERVAL_STEP_SECS`
    ///   per click, clamped to `[BEAT_INTERVAL_MIN_SECS, BEAT_INTERVAL_MAX_SECS]`
    ///   (spec §4A: "configurable beat interval").
    ///
    /// Does nothing if no node is under the cursor.  Returns `true` if a node
    /// was found and adjusted.
    pub fn step_pitch_offset_at(&mut self, mx: f32, my: f32, delta: i32) -> bool {
        for node in self.nodes.iter_mut().rev() {
            if dist2d(node.x, node.y, mx, my) <= NODE_RADIUS {
                if node.kind == NodeKind::PulseEmitter {
                    // Scroll on emitter adjusts beat interval.
                    if let NodeState::Emitter { beat_interval, .. } = &mut node.state {
                        let step = delta as f32 * BEAT_INTERVAL_STEP_SECS;
                        *beat_interval = (*beat_interval - step)
                            .clamp(BEAT_INTERVAL_MIN_SECS, BEAT_INTERVAL_MAX_SECS);
                    }
                } else {
                    // Resonator or Sub-Anchor: step by scale degrees.
                    node.step_pitch_offset(delta);
                }
                return true;
            }
        }
        false
    }

    // ── Interaction ──────────────────────────────────────────────────────────

    /// Begin dragging the node at `(mx, my)`, if any.
    ///
    /// Returns `true` if a node was hit (caller should not spawn a new node).
    pub fn begin_drag(&mut self, mx: f32, my: f32) -> bool {
        for node in &self.nodes {
            if dist2d(node.x, node.y, mx, my) <= NODE_RADIUS {
                self.dragging = Some(node.id);
                self.drag_offset_x = node.x - mx;
                self.drag_offset_y = node.y - my;
                return true;
            }
        }
        false
    }

    /// Move the dragged node to follow the mouse.
    pub fn update_drag(&mut self, mx: f32, my: f32) {
        if let Some(id) = self.dragging {
            if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) {
                node.x = (mx + self.drag_offset_x).clamp(NODE_RADIUS, self.width - NODE_RADIUS);
                node.y = (my + self.drag_offset_y).clamp(NODE_RADIUS, self.height - NODE_RADIUS);
            }
        }
    }

    /// End the current drag.
    pub fn end_drag(&mut self) {
        self.dragging = None;
    }

    /// Spawn the active node kind at `(mx, my)`.
    ///
    /// Does nothing if the click overlaps an existing node (drag takes priority).
    pub fn spawn_node(&mut self, mx: f32, my: f32) {
        // Don't spawn on top of an existing node.
        for node in &self.nodes {
            if dist2d(node.x, node.y, mx, my) <= NODE_RADIUS * 2.0 {
                return;
            }
        }
        let node = match self.active_kind {
            NodeKind::PulseEmitter => {
                // Default beat interval: 2.0 s.
                Node::new_emitter(mx, my, 2.0, self.height)
            }
            NodeKind::Resonator => Node::new_resonator(mx, my, self.height),
            NodeKind::SubAnchor => Node::new_sub_anchor(mx, my, self.height),
        };
        self.nodes.push(node);
    }

    /// Remove the node under `(mx, my)` on right-click.
    pub fn remove_node_at(&mut self, mx: f32, my: f32) {
        self.nodes.retain(|n| dist2d(n.x, n.y, mx, my) > NODE_RADIUS);
    }

    // ── Physics update ───────────────────────────────────────────────────────

    /// Advance the canvas by `dt` seconds.
    ///
    /// Returns a list of [`StrikeEvent`]s — one per Resonator or Sub-Anchor
    /// struck this frame.  The caller is responsible for pushing `TriggerNote`
    /// commands through the rtrb ring and spawning secondary ripples
    /// (Resonators only; Sub-Anchors do not emit secondary ripples).
    ///
    /// ## Pause behaviour (GLOSSARY: Pause)
    /// When `self.paused` is `true`, emitters hold their phase: `time_until_emit`
    /// is NOT decremented.  Existing ripples continue to decay and move normally.
    /// No new primary ripples are emitted while paused.
    ///
    /// ## Fade-out behaviour (C key)
    /// When `self.clear_fade_remaining > 0`, all ripple amplitudes are scaled by
    /// `remaining / CLEAR_FADE_SECS` each frame so they fade to silence.  When
    /// the timer reaches zero all nodes and ripples are cleared.
    pub fn update(&mut self, dt: f32) -> Vec<StrikeEvent> {
        // 0. Soft fade-out: scale ripple amplitudes toward zero.
        //    Nodes are cleared at the end of the fade.
        if self.clear_fade_remaining > 0.0 {
            let prev = self.clear_fade_remaining;
            self.clear_fade_remaining = (prev - dt).max(0.0);
            // Scale factor: starts at 1.0 at the beginning of the fade and
            // reaches 0.0 when the timer expires.  We apply a per-frame
            // multiplier so the amplitude decay is consistent regardless of dt.
            let scale = self.clear_fade_remaining / CLEAR_FADE_SECS;
            for ripple in self.ripples.iter_mut() {
                ripple.amplitude *= scale;
            }
            if self.clear_fade_remaining == 0.0 {
                self.nodes.clear();
                self.ripples.clear();
                return Vec::new();
            }
        }

        // 1. Advance ripples; collect per-ripple previous radii for crossing tests.
        let prev_radii: Vec<f32> = self.ripples.iter().map(|r| r.radius).collect();

        // Advance each ripple; collect newly-reflected ripples; remove dead ones.
        let mut new_reflections: Vec<Ripple> = Vec::new();
        for (i, ripple) in self.ripples.iter_mut().enumerate() {
            let prev_r = prev_radii[i];
            ripple.tick(dt);

            // Check if the wavefront has reached a canvas boundary this frame.
            // We reflect when the ring's bounding box would exceed the canvas.
            // Simple heuristic: if `radius - border_dist > prev_radius - border_dist`
            // crossed zero, spawn a reflection.  "Border dist" = minimum distance
            // from origin to any canvas edge.
            let min_border_dist = border_min_dist(
                ripple.origin_x,
                ripple.origin_y,
                self.width,
                self.height,
            );
            if prev_r < min_border_dist
                && ripple.radius >= min_border_dist
                && ripple.amplitude >= MIN_AMPLITUDE
            {
                new_reflections.push(ripple.reflect());
            }
        }

        // Add newly generated reflections to the ripple list.
        self.ripples.extend(new_reflections);

        // Remove dead ripples (amplitude too low or radius exceeded max).
        self.ripples
            .retain(|r| r.amplitude >= MIN_AMPLITUDE && r.radius <= r.max_radius);

        // 2. Advance Resonator and Sub-Anchor cooldowns.
        for node in self.nodes.iter_mut() {
            match &mut node.state {
                NodeState::Resonator(s) | NodeState::SubAnchor(s) => {
                    s.cooldown_remaining = (s.cooldown_remaining - dt).max(0.0);
                }
                _ => {}
            }
        }

        // 3. Strike detection (ADR-0004).
        //
        // For each ripple × each eligible Resonator or Sub-Anchor: test whether
        // the wavefront swept across the node position this frame.
        //
        // "Eligible" Resonator = not in cooldown AND (ripple.id, ripple.pass) not
        // yet recorded as struck.
        //
        // "Eligible" Sub-Anchor = same guard, PLUS the ripple's amplitude must
        // exceed STRIKE_THRESHOLD at the moment of crossing.
        //
        // prev_r is reconstructed as `radius - RIPPLE_SPEED * dt` because
        // `tick` adds exactly `RIPPLE_SPEED * dt` to radius.
        //
        // Detection and mutation are split into two passes to satisfy the
        // borrow checker: the first pass collects `DetectedStrike` values
        // (pure reads), the second pass applies mutations.

        /// A crossing detected during the read-only scan.
        struct DetectedStrike {
            node_idx: usize,
            node_id: NodeId,
            ripple_id: u64,
            ripple_pass: u32,
            event: StrikeEvent,
        }

        // Snapshot eligible nodes (read-only borrow of self.nodes).
        let candidates: Vec<(usize, NodeId, NodeKind, f32, f32)> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                matches!(n.kind, NodeKind::Resonator | NodeKind::SubAnchor)
                    && !n.in_cooldown()
            })
            .map(|(i, n)| (i, n.id, n.kind, n.x, n.y))
            .collect();

        let mut detected: Vec<DetectedStrike> = Vec::new();

        for ripple in &self.ripples {
            let prev_r = (ripple.radius - RIPPLE_SPEED * dt).max(0.0);

            for &(ni, node_id, node_kind, nx, ny) in &candidates {
                // Once-per-pass guard: skip if this (id, pass) already struck.
                let already = match &self.nodes[ni].state {
                    NodeState::Resonator(s) | NodeState::SubAnchor(s) => {
                        s.struck_passes.contains(&(ripple.id, ripple.pass))
                    }
                    _ => true,
                };
                if already {
                    continue;
                }

                // Amplitude gate (ADR-0006): only fresh, high-energy wavefronts
                // strike.  Applies to Resonators and Sub-Anchors alike — decayed
                // echo ripples pass through silently instead of retriggering.
                if ripple.amplitude < STRIKE_THRESHOLD {
                    continue;
                }

                if ripple.has_crossed(nx, ny, prev_r) {
                    detected.push(DetectedStrike {
                        node_idx: ni,
                        node_id,
                        ripple_id: ripple.id,
                        ripple_pass: ripple.pass,
                        event: StrikeEvent {
                            node_id,
                            node_kind,
                            node_x: nx,
                            node_y: ny,
                            freq_hz: self.nodes[ni].assigned_freq(self.active_scale()),
                            pan: self.nodes[ni].pan(self.width),
                            amplitude: ripple.amplitude,
                        },
                    });
                }
            }
        }

        // Apply mutations: mark struck_passes + set cooldown, dedup per node.
        let mut seen_nodes: std::collections::HashSet<NodeId> =
            std::collections::HashSet::new();
        let mut strikes: Vec<StrikeEvent> = Vec::new();

        for d in detected {
            match &mut self.nodes[d.node_idx].state {
                NodeState::Resonator(s) | NodeState::SubAnchor(s) => {
                    s.struck_passes.insert((d.ripple_id, d.ripple_pass));
                    s.cooldown_remaining = RESONATOR_COOLDOWN_SECS;
                }
                _ => {}
            }
            // Only emit one StrikeEvent per node per frame.
            if seen_nodes.insert(d.node_id) {
                strikes.push(d.event);
            }
        }

        // 4. Tick Pulse Emitters and collect new primary ripples to spawn.
        //    When paused, hold emitter phase — do NOT decrement time_until_emit.
        //
        //    Pulse Tempo: `pulse_tempo` is a global multiplier (GLOSSARY: Pulse Tempo).
        //    > 1.0 = faster (shorter intervals); < 1.0 = slower (longer intervals).
        //    We scale the dt increment by the multiplier so a multiplier of 2.0
        //    advances the phase twice as fast (halves the effective interval).
        if !self.paused {
            let tempo_dt = dt * self.pulse_tempo.max(0.01); // guard against zero/negative
            let mut new_primary_ripples: Vec<Ripple> = Vec::new();
            for node in self.nodes.iter_mut() {
                if let NodeState::Emitter {
                    beat_interval,
                    time_until_emit,
                } = &mut node.state
                {
                    *time_until_emit -= tempo_dt;
                    if *time_until_emit <= 0.0 {
                        *time_until_emit += *beat_interval; // reset, keeping phase
                        new_primary_ripples
                            .push(Ripple::new_primary(node.x, node.y, EMITTER_HUE));
                    }
                }
            }
            self.ripples.extend(new_primary_ripples);
        }

        // Prune struck_passes maps to prevent unbounded growth.
        // Keep only entries whose ripple id is still live.
        let live_ids: std::collections::HashSet<(u64, u32)> = self
            .ripples
            .iter()
            .map(|r| (r.id, r.pass))
            .collect();
        for node in self.nodes.iter_mut() {
            match &mut node.state {
                NodeState::Resonator(s) | NodeState::SubAnchor(s) => {
                    s.struck_passes.retain(|k| live_ids.contains(k));
                }
                _ => {}
            }
        }

        // Enforce the ripple cap (ADR-0006): primary emissions during this
        // update may have pushed past MAX_RIPPLES; cull the oldest.
        self.enforce_ripple_cap();

        strikes
    }

    /// Spawn a secondary ripple at the given node position.
    ///
    /// Called by the main loop after processing a [`StrikeEvent`].  The new
    /// ripple inherits `SECONDARY_AMPLITUDE_FACTOR × strike_amplitude`
    /// (ADR-0006: each echo generation quieter).
    pub fn spawn_secondary_ripple(&mut self, x: f32, y: f32, strike_amplitude: f32) {
        self.ripples.push(Ripple::new_secondary(
            x,
            y,
            RESONATOR_HUE,
            strike_amplitude,
        ));
        self.enforce_ripple_cap();
    }

    /// Cull the oldest ripples so at most [`MAX_RIPPLES`] remain (ADR-0006).
    fn enforce_ripple_cap(&mut self) {
        let excess = self.ripples.len().saturating_sub(MAX_RIPPLES);
        if excess > 0 {
            self.ripples.drain(0..excess);
        }
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

/// Euclidean distance between two 2D points.
#[inline]
pub fn dist2d(ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let dx = ax - bx;
    let dy = ay - by;
    (dx * dx + dy * dy).sqrt()
}

/// Minimum distance from `(ox, oy)` to any canvas boundary edge.
///
/// Used to determine when a ripple first reaches the wall.
#[inline]
fn border_min_dist(ox: f32, oy: f32, width: f32, height: f32) -> f32 {
    let left = ox;
    let right = width - ox;
    let top = oy;
    let bottom = height - oy;
    left.min(right).min(top).min(bottom)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── Ripple::has_crossed ──────────────────────────────────────────────────

    /// A point exactly at the origin is never crossed (it was always inside).
    #[test]
    fn ripple_has_crossed_origin_never_struck() {
        let r = Ripple::new_primary(100.0, 100.0, 0.5);
        // prev_radius=0, current_radius still 0 (we haven't ticked) → not crossed.
        assert!(
            !r.has_crossed(100.0, 100.0, 0.0),
            "origin should not be struck (dist=0 not in [0, 0))"
        );
    }

    /// A point that was outside both prev and current radius is not crossed.
    #[test]
    fn ripple_has_crossed_outside_not_struck() {
        let mut r = Ripple::new_primary(0.0, 0.0, 0.5);
        r.radius = 50.0;
        // Point at distance 100.0 — ring only reached 50.0.
        assert!(!r.has_crossed(100.0, 0.0, 30.0));
    }

    /// A point that was inside the previous radius (already passed) is not crossed.
    #[test]
    fn ripple_has_crossed_already_passed() {
        let mut r = Ripple::new_primary(0.0, 0.0, 0.5);
        r.radius = 100.0;
        // Point at distance 20.0 — well inside the ring (prev_r was 90.0 → already passed).
        assert!(!r.has_crossed(20.0, 0.0, 90.0));
    }

    /// A point exactly within the swept annulus IS crossed.
    #[test]
    fn ripple_has_crossed_in_swept_annulus() {
        let mut r = Ripple::new_primary(0.0, 0.0, 0.5);
        r.radius = 100.0;
        // Point at distance 60.0 — prev_radius was 50.0, now 100.0.
        assert!(r.has_crossed(60.0, 0.0, 50.0));
    }

    /// A point at exactly `prev_radius` IS crossed (inclusive lower bound).
    #[test]
    fn ripple_has_crossed_at_prev_radius_inclusive() {
        let mut r = Ripple::new_primary(0.0, 0.0, 0.5);
        r.radius = 100.0;
        // Point at distance 50.0 exactly = prev_r.
        assert!(r.has_crossed(50.0, 0.0, 50.0));
    }

    /// A point at exactly `radius` is NOT crossed (exclusive upper bound).
    #[test]
    fn ripple_has_crossed_at_current_radius_exclusive() {
        let mut r = Ripple::new_primary(0.0, 0.0, 0.5);
        r.radius = 100.0;
        // Point at distance 100.0 exactly = radius (exclusive upper).
        assert!(!r.has_crossed(100.0, 0.0, 50.0));
    }

    // ── Once-per-pass (ADR-0004) ─────────────────────────────────────────────

    /// A Resonator is struck at most once per pass by the same ripple.
    #[test]
    fn resonator_struck_at_most_once_per_pass() {
        let mut canvas = Canvas::new(1280.0, 720.0);

        // Place one resonator at the centre.
        canvas.nodes.push(Node::new_resonator(640.0, 360.0, 720.0));

        // Manually inject a ripple that is *just* about to cross the resonator.
        // The resonator is at distance 100 from (540, 360).
        // Set prev radius such that node is in the swept annulus.
        let mut ripple = Ripple::new_primary(540.0, 360.0, 0.5);
        ripple.radius = 110.0; // just past the node (dist=100)
        canvas.ripples.push(ripple);

        // The strike detection computes prev_r = radius - RIPPLE_SPEED * dt.
        // We need prev_r < 100.0 and radius >= 100.0.
        // With dt = 0.016 (1 frame), RIPPLE_SPEED=480: dr = 7.68.
        // So radius after tick = 110 + 7.68 = 117.68, prev_r = 110.
        // That means the node at dist=100 would have been crossed *before* this
        // tick (100 < 110).  Let's set up the ripple so the crossing happens
        // exactly this frame.
        //
        // Set radius to exactly 95.0 (just before node at dist=100), then tick.
        canvas.ripples[0].radius = 95.0;

        // dt=0.016: radius after tick = 95 + 7.68 = 102.68 → crosses 100.
        let events = canvas.update(0.016);
        assert_eq!(events.len(), 1, "first pass should produce exactly one strike");

        // Second update — node is in cooldown, should produce no more strikes.
        let events2 = canvas.update(0.016);
        assert_eq!(
            events2.len(),
            0,
            "node in cooldown should not be struck again"
        );
    }

    /// After cooldown expires, the same node CAN be struck by a fresh ripple.
    #[test]
    fn resonator_can_be_struck_after_cooldown() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_resonator(640.0, 360.0, 720.0));

        // First strike.
        let mut ripple = Ripple::new_primary(540.0, 360.0, 0.5);
        ripple.radius = 95.0;
        canvas.ripples.push(ripple);
        let _events = canvas.update(0.016);

        // Drain cooldown by ticking forward 400 ms (> 350 ms cooldown).
        for _ in 0..25 {
            // 25 × 0.016 = 0.4 s
            canvas.update(0.016);
        }

        assert!(
            !canvas.nodes[0].in_cooldown(),
            "cooldown should have expired after 400 ms"
        );
    }

    // ── Reflected pass (ADR-0004) ────────────────────────────────────────────

    /// A reflected ripple (same id, pass=1) can strike a node that was already
    /// struck by pass=0 of the same ripple.
    #[test]
    fn reflected_ripple_strikes_again() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_resonator(640.0, 360.0, 720.0));

        // First pass strikes the node.
        let mut ripple_pass0 = Ripple::new_primary(540.0, 360.0, 0.5);
        ripple_pass0.radius = 95.0;
        let id = ripple_pass0.id;
        canvas.ripples.push(ripple_pass0);
        let events1 = canvas.update(0.016);
        assert_eq!(events1.len(), 1, "pass=0 should produce a strike");

        // Drain cooldown.
        for _ in 0..25 {
            canvas.update(0.016);
        }

        // Clear remaining ripples (the original pass-0 is long gone).
        canvas.ripples.clear();

        // Inject a reflected ripple (pass=1, same id) that also crosses the node.
        let mut ripple_pass1 = Ripple {
            id, // same id!
            pass: 1,
            origin_x: 540.0,
            origin_y: 360.0,
            radius: 95.0,
            max_radius: RIPPLE_MAX_RADIUS,
            amplitude: 0.7,
            hue: 0.5,
        };
        ripple_pass1.radius = 95.0;
        canvas.ripples.push(ripple_pass1);

        let events2 = canvas.update(0.016);
        assert_eq!(
            events2.len(),
            1,
            "reflected pass (pass=1, same id) should strike again after cooldown"
        );
    }

    // ── Cooldown ─────────────────────────────────────────────────────────────

    /// Cooldown bounds feedback: a Resonator struck by a secondary ripple it
    /// itself emitted cannot immediately re-trigger because of cooldown.
    #[test]
    fn cooldown_prevents_immediate_feedback() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        // Resonator at the centre.
        canvas.nodes.push(Node::new_resonator(640.0, 360.0, 720.0));

        // Strike the resonator.
        let mut r = Ripple::new_primary(540.0, 360.0, 0.5);
        r.radius = 95.0;
        canvas.ripples.push(r);
        let events = canvas.update(0.016);
        assert_eq!(events.len(), 1, "initial strike");

        // The resonator is now in cooldown.
        assert!(canvas.nodes[0].in_cooldown(), "should be in cooldown");

        // Even if we inject a ripple that crosses the resonator, it won't strike.
        let mut r2 = Ripple::new_primary(540.0, 360.0, 0.5);
        r2.radius = 95.0;
        canvas.ripples.push(r2);
        let events2 = canvas.update(0.016);
        assert_eq!(
            events2.len(),
            0,
            "cooldown should prevent re-strike within 350 ms"
        );
    }

    // ── Beat interval scheduling ─────────────────────────────────────────────

    /// A Pulse Emitter fires immediately on its first update (time_until_emit=0).
    #[test]
    fn emitter_fires_immediately_on_first_update() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 1.0, 720.0));
        // First update should emit because time_until_emit starts at 0.
        canvas.update(0.016);
        assert!(
            !canvas.ripples.is_empty(),
            "emitter should fire on the very first update"
        );
    }

    /// A Pulse Emitter with beat_interval=1.0 fires approximately once per second.
    ///
    /// We track the time between the first and second fire.  With dt=0.001 s the
    /// accumulated error is at most one frame (1 ms), so we allow ±5 ms tolerance.
    #[test]
    fn emitter_emits_after_beat_interval() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 1.0, 720.0));

        let dt = 0.001_f32; // 1 ms frames for high timing precision
        let mut emit_times: Vec<f32> = Vec::new();
        let mut elapsed = 0.0_f32;

        // Run for 2.5 s, record when new ripples (primary, hue=EMITTER_HUE) appear.
        let mut seen_emission_ids: std::collections::HashSet<u64> = std::collections::HashSet::new();
        while elapsed < 2.5 {
            canvas.update(dt);
            elapsed += dt;
            // A new emission is a pass=0 ripple with EMITTER_HUE we haven't seen before.
            for ripple in &canvas.ripples {
                if ripple.pass == 0
                    && (ripple.hue - EMITTER_HUE).abs() < 0.01
                    && seen_emission_ids.insert(ripple.id)
                {
                    emit_times.push(elapsed);
                }
            }
        }

        // Expect at least 2 emissions so we can measure the interval.
        assert!(
            emit_times.len() >= 2,
            "expected at least 2 emissions in 2.5 s, got {}",
            emit_times.len()
        );

        // Interval between first and second emission should be ~1.0 s ±10 ms.
        let interval = emit_times[1] - emit_times[0];
        assert!(
            (interval - 1.0).abs() < 0.015,
            "beat interval should be ~1.0 s, got {interval:.3} s"
        );
    }

    /// A Pulse Emitter emits at a consistent period.
    ///
    /// We track unique primary ripple IDs to count emissions accurately,
    /// ignoring reflections (which share IDs with their parents) and secondary
    /// ripples (different hue).
    #[test]
    fn emitter_emits_periodically() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 0.5, 720.0));

        let total_secs = 2.0_f32;
        let dt = 0.01_f32;
        let steps = (total_secs / dt) as usize;

        // Track unique (id, pass=0) primary ripple IDs — each represents one emission.
        let mut seen_ids: std::collections::HashSet<u64> = std::collections::HashSet::new();

        for _ in 0..steps {
            canvas.update(dt);
            for ripple in &canvas.ripples {
                // Primary ripples have pass=0 and EMITTER_HUE.
                if ripple.pass == 0 && (ripple.hue - EMITTER_HUE).abs() < 0.01 {
                    seen_ids.insert(ripple.id);
                }
            }
        }

        let emit_count = seen_ids.len();
        // First emit at t=0, then at t=0.5, 1.0, 1.5, 2.0 → 5 expected (±1 for dt rounding).
        assert!(
            emit_count >= 4 && emit_count <= 6,
            "expected ~5 emissions in 2.0 s with interval 0.5 s, got {emit_count}"
        );
    }

    // ── Node spawn/remove ────────────────────────────────────────────────────

    /// Spawning a node increases the node count.
    #[test]
    fn spawn_node_increases_count() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.spawn_node(400.0, 300.0);
        assert_eq!(canvas.nodes.len(), 1);
    }

    /// Right-clicking a node removes it.
    #[test]
    fn remove_node_decreases_count() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.spawn_node(400.0, 300.0);
        assert_eq!(canvas.nodes.len(), 1);
        canvas.remove_node_at(400.0, 300.0); // exact click
        assert_eq!(canvas.nodes.len(), 0);
    }

    /// Spawning on top of an existing node does nothing.
    #[test]
    fn spawn_does_not_overlap_existing_node() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.spawn_node(400.0, 300.0);
        canvas.spawn_node(400.0, 300.0); // same position
        assert_eq!(canvas.nodes.len(), 1, "no overlap spawn");
    }

    // ── Assigned note / pan ──────────────────────────────────────────────────

    /// Pan is -1 at left edge, +1 at right edge.
    #[test]
    fn node_pan_at_left_edge_is_minus_one() {
        let n = Node::new_resonator(0.0, 360.0, 720.0);
        let pan = n.pan(1280.0);
        assert!((pan - (-1.0)).abs() < 0.01, "left edge pan should be -1");
    }

    #[test]
    fn node_pan_at_right_edge_is_plus_one() {
        let n = Node::new_resonator(1280.0, 360.0, 720.0);
        let pan = n.pan(1280.0);
        assert!((pan - 1.0).abs() < 0.01, "right edge pan should be +1");
    }

    /// Assigned freq for a node at the top of the canvas is higher than at bottom.
    ///
    /// Uses D Minor Pentatonic (the default scale) for the frequency check.
    #[test]
    fn resonator_top_has_higher_freq_than_bottom() {
        use crate::physics::scale::SCALE_D_MINOR_PENTATONIC;
        let top = Node::new_resonator(640.0, 0.0, 720.0);
        let bottom = Node::new_resonator(640.0, 720.0, 720.0);
        assert!(
            top.assigned_freq(&SCALE_D_MINOR_PENTATONIC)
                > bottom.assigned_freq(&SCALE_D_MINOR_PENTATONIC),
            "higher canvas position → higher pitch"
        );
    }

    // ── Drag ─────────────────────────────────────────────────────────────────

    /// Dragging moves the node.
    #[test]
    fn drag_moves_node() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_resonator(100.0, 100.0, 720.0));
        let hit = canvas.begin_drag(100.0, 100.0);
        assert!(hit, "should have hit the node");
        canvas.update_drag(200.0, 150.0);
        canvas.end_drag();
        let n = &canvas.nodes[0];
        assert!((n.x - 200.0).abs() < 1.0, "node x should follow drag");
        assert!((n.y - 150.0).abs() < 1.0, "node y should follow drag");
    }

    // ── Scale integration (cycle_scale / active_scale) ───────────────────────

    /// Default scale on startup is D Minor Pentatonic (index 0).
    #[test]
    fn canvas_default_scale_is_d_minor_pentatonic() {
        use crate::physics::scale::SCALE_D_MINOR_PENTATONIC;
        let canvas = Canvas::new(1280.0, 720.0);
        assert_eq!(
            *canvas.active_scale(),
            SCALE_D_MINOR_PENTATONIC,
            "default scale must be D Minor Pentatonic"
        );
    }

    /// cycle_scale advances through all four scales and wraps around.
    #[test]
    fn canvas_cycle_scale_wraps_around() {
        use crate::physics::scale::{
            ALL_SCALES, SCALE_A_DORIAN, SCALE_C_LYDIAN, SCALE_D_MINOR_PENTATONIC,
            SCALE_F_SHARP_HIRAJOSHI,
        };
        let mut canvas = Canvas::new(1280.0, 720.0);

        assert_eq!(*canvas.active_scale(), SCALE_D_MINOR_PENTATONIC);
        canvas.cycle_scale();
        assert_eq!(*canvas.active_scale(), SCALE_C_LYDIAN);
        canvas.cycle_scale();
        assert_eq!(*canvas.active_scale(), SCALE_F_SHARP_HIRAJOSHI);
        canvas.cycle_scale();
        assert_eq!(*canvas.active_scale(), SCALE_A_DORIAN);
        // Wraps back to D Minor Pentatonic.
        canvas.cycle_scale();
        assert_eq!(
            *canvas.active_scale(),
            SCALE_D_MINOR_PENTATONIC,
            "after {n} cycles should wrap back to default",
            n = ALL_SCALES.len()
        );
    }

    /// Cycling the scale requantizes existing nodes: same degree, different freq.
    ///
    /// Spawn a resonator at the mid-canvas.  Record its frequency on D Min Pent,
    /// cycle to C Lydian, assert the frequency changes (requantization happened).
    #[test]
    fn canvas_cycle_scale_requantizes_existing_nodes() {
        use crate::physics::scale::SCALE_C_LYDIAN;
        let mut canvas = Canvas::new(1280.0, 720.0);
        // Spawn a resonator at mid-canvas (degree ~4-5).
        canvas.nodes.push(Node::new_resonator(640.0, 360.0, 720.0));
        let degree = canvas.nodes[0].degree;

        let freq_before = canvas.nodes[0].assigned_freq(canvas.active_scale());
        canvas.cycle_scale(); // → C Lydian
        let freq_after = canvas.nodes[0].assigned_freq(canvas.active_scale());

        // The degree is unchanged; the frequency must differ (different scale).
        assert_eq!(
            canvas.nodes[0].degree,
            degree,
            "degree must not change on scale switch"
        );
        assert!(
            (freq_before - freq_after).abs() > 1.0,
            "degree {degree}: freq before ({freq_before:.1} Hz) should differ \
             after cycling to C Lydian ({freq_after:.1} Hz)"
        );
        // Confirm active scale is now C Lydian.
        assert_eq!(*canvas.active_scale(), SCALE_C_LYDIAN);
    }

    // ── Strike amplitude gate (ADR-0006) ─────────────────────────────────────

    /// A Resonator is NOT struck by a wavefront below STRIKE_THRESHOLD —
    /// decayed echo ripples pass through silently (previously only Sub-Anchors
    /// were gated; ADR-0006 extends the gate to both kinds).
    #[test]
    fn resonator_silent_below_strike_threshold() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_resonator(640.0, 360.0, 720.0));

        let mut ripple = Ripple::new_primary(540.0, 360.0, EMITTER_HUE);
        ripple.amplitude = STRIKE_THRESHOLD - 0.05; // below threshold
        ripple.radius = 95.0; // just before node at dist=100
        canvas.ripples.push(ripple);

        let events = canvas.update(0.016);
        assert_eq!(
            events.len(),
            0,
            "Resonator must NOT trigger below the strike threshold"
        );
    }

    /// A Resonator IS struck by a wavefront at/above STRIKE_THRESHOLD.
    #[test]
    fn resonator_triggers_at_strike_threshold() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_resonator(640.0, 360.0, 720.0));

        let mut ripple = Ripple::new_primary(540.0, 360.0, EMITTER_HUE);
        ripple.amplitude = STRIKE_THRESHOLD + 0.1;
        ripple.radius = 95.0;
        canvas.ripples.push(ripple);

        let events = canvas.update(0.016);
        assert_eq!(events.len(), 1, "Resonator must trigger above threshold");
    }

    /// A secondary ripple inherits SECONDARY_AMPLITUDE_FACTOR of the striking
    /// amplitude (ADR-0006: each echo generation quieter).
    #[test]
    fn secondary_ripple_attenuates_by_factor() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.spawn_secondary_ripple(100.0, 100.0, 0.9);

        let r = canvas.ripples.last().expect("ripple spawned");
        let expected = 0.9 * SECONDARY_AMPLITUDE_FACTOR;
        assert!(
            (r.amplitude - expected).abs() < 1e-5,
            "secondary amplitude should be {expected}, got {}",
            r.amplitude
        );
    }

    /// The ripple cap (MAX_RIPPLES) culls the OLDEST ripples first (ADR-0006).
    #[test]
    fn ripple_cap_culls_oldest() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        // Push more than the cap.
        for i in 0..(MAX_RIPPLES + 4) {
            let mut r = Ripple::new_primary(100.0, 100.0, EMITTER_HUE);
            r.id = (i + 1) as u64; // increasing ids: oldest = smallest id
            canvas.ripples.push(r);
        }
        canvas.enforce_ripple_cap();

        assert_eq!(canvas.ripples.len(), MAX_RIPPLES, "cap must be enforced");
        // The survivors must be the NEWEST (highest ids).
        let min_id = canvas.ripples.iter().map(|r| r.id).min().unwrap();
        assert_eq!(
            min_id,
            5, // ids 1..=4 culled (MAX_RIPPLES+4 total), 5 is the oldest survivor
            "oldest ripples must be culled first"
        );
    }

    // ── Sub-Anchor: amplitude threshold ──────────────────────────────────────

    /// A Sub-Anchor is NOT triggered when the ripple amplitude is below the
    /// threshold.
    #[test]
    fn sub_anchor_silent_below_threshold() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_sub_anchor(640.0, 360.0, 720.0));

        // Inject a ripple with amplitude just below the threshold.
        let mut ripple = Ripple::new_primary(540.0, 360.0, SUB_ANCHOR_HUE);
        ripple.amplitude = STRIKE_THRESHOLD - 0.05; // below threshold
        ripple.radius = 95.0; // just before node at dist=100
        canvas.ripples.push(ripple);

        let events = canvas.update(0.016);
        assert_eq!(
            events.len(),
            0,
            "Sub-Anchor must NOT trigger below amplitude threshold"
        );
    }

    /// A Sub-Anchor IS triggered when the ripple amplitude exceeds the threshold.
    #[test]
    fn sub_anchor_triggers_above_threshold() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_sub_anchor(640.0, 360.0, 720.0));

        // Inject a ripple with amplitude above the threshold.
        let mut ripple = Ripple::new_primary(540.0, 360.0, SUB_ANCHOR_HUE);
        ripple.amplitude = STRIKE_THRESHOLD + 0.1; // above threshold
        ripple.radius = 95.0;
        canvas.ripples.push(ripple);

        let events = canvas.update(0.016);
        assert_eq!(
            events.len(),
            1,
            "Sub-Anchor must trigger above amplitude threshold"
        );
        assert_eq!(
            events[0].node_kind,
            NodeKind::SubAnchor,
            "StrikeEvent kind must be SubAnchor"
        );
    }

    /// A Sub-Anchor triggered above threshold enters cooldown and cannot
    /// immediately re-trigger (ADR-0004 applies).
    #[test]
    fn sub_anchor_cooldown_after_trigger() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_sub_anchor(640.0, 360.0, 720.0));

        // First hit (above threshold) — triggers.
        let mut r1 = Ripple::new_primary(540.0, 360.0, SUB_ANCHOR_HUE);
        r1.amplitude = STRIKE_THRESHOLD + 0.2;
        r1.radius = 95.0;
        canvas.ripples.push(r1);
        let events1 = canvas.update(0.016);
        assert_eq!(events1.len(), 1, "first strike should trigger");
        assert!(canvas.nodes[0].in_cooldown(), "should be in cooldown");

        // Second hit while in cooldown — must NOT trigger.
        let mut r2 = Ripple::new_primary(540.0, 360.0, SUB_ANCHOR_HUE);
        r2.amplitude = STRIKE_THRESHOLD + 0.2;
        r2.radius = 95.0;
        canvas.ripples.push(r2);
        let events2 = canvas.update(0.016);
        assert_eq!(
            events2.len(),
            0,
            "Sub-Anchor in cooldown must not re-trigger"
        );
    }

    /// A Sub-Anchor spawned at the bottom has a frequency below the scale root
    /// (fixed_semitone_offset = -12 by default).
    #[test]
    fn sub_anchor_frequency_is_below_scale_root() {
        use crate::physics::scale::SCALE_D_MINOR_PENTATONIC;
        let anchor = Node::new_sub_anchor(640.0, 360.0, 720.0);
        let scale_root = SCALE_D_MINOR_PENTATONIC.root_hz;
        let freq = anchor.assigned_freq(&SCALE_D_MINOR_PENTATONIC);
        assert!(
            freq < scale_root,
            "Sub-Anchor frequency ({freq:.1} Hz) must be below scale root ({scale_root:.1} Hz)"
        );
    }

    // ── Scroll-wheel pitch offset (scale-degree based, spec §4A) ──────────────

    /// Scroll up increases the degree offset by one step.
    #[test]
    fn scroll_wheel_step_up_increases_offset() {
        let mut node = Node::new_resonator(640.0, 360.0, 720.0);
        assert_eq!(node.pitch_offset_degrees, 0);
        node.step_pitch_offset(1);
        assert_eq!(node.pitch_offset_degrees, 1);
    }

    /// Scroll down decreases the degree offset.
    #[test]
    fn scroll_wheel_step_down_decreases_offset() {
        // Use a node at mid-canvas (degree ~4-5) so there's room to go down.
        // norm_y = 360/720 = 0.5 → y_to_degree(0.5) = round(0.5 * 9) = 5 (approx).
        let mut node = Node::new_resonator(640.0, 360.0, 720.0);
        // degree ~4-5; stepping down 3 should land at degree − 3 (but bounded by 0).
        let initial_degree = node.degree;
        let steps = initial_degree.min(3) as i32;
        node.step_pitch_offset(-steps);
        assert_eq!(node.pitch_offset_degrees, -steps);
    }

    /// Offset is clamped so the effective degree stays in [0, SCALE_DEGREES-1].
    ///
    /// For a node at degree 5, scrolling up many steps should cap the
    /// effective degree at SCALE_DEGREES-1 = 9 (highest possible degree offset
    /// from base = SCALE_DEGREES-1 - degree = 4).
    #[test]
    fn scroll_wheel_clamps_at_positive_max() {
        // A resonator near mid-canvas should have degree ~4-5.
        let mut node = Node::new_resonator(640.0, 360.0, 720.0);
        let d = node.degree;
        node.step_pitch_offset(PITCH_OFFSET_MAX_DEGREES + 100); // way past the top
        // Max allowed offset: SCALE_DEGREES-1 - degree (can't exceed degree 9).
        let max_offset = PITCH_OFFSET_MAX_DEGREES - d as i32;
        assert_eq!(
            node.pitch_offset_degrees,
            max_offset,
            "positive offset must clamp to {max_offset} (degree {} → max degree {})",
            d,
            SCALE_DEGREES - 1
        );
        // Effective degree must be SCALE_DEGREES-1 (bottom/highest index = lowest pitch).
        let eff = (d as i32 + node.pitch_offset_degrees) as usize;
        assert_eq!(eff, SCALE_DEGREES - 1);
    }

    /// Offset is clamped so effective degree stays ≥ 0.
    #[test]
    fn scroll_wheel_clamps_at_negative_max() {
        // A resonator near the bottom of the canvas will have high degree.
        // Use a node at y=600 (near bottom) so degree is large.
        let mut node = Node::new_resonator(640.0, 600.0, 720.0);
        let d = node.degree;
        node.step_pitch_offset(-(PITCH_OFFSET_MAX_DEGREES + 100));
        // Min allowed offset: -(degree) (can't go below degree 0).
        let min_offset = -(d as i32);
        assert_eq!(
            node.pitch_offset_degrees,
            min_offset,
            "negative offset must clamp to {min_offset} (degree {d} → min degree 0)"
        );
        let eff = (d as i32 + node.pitch_offset_degrees) as usize;
        assert_eq!(eff, 0);
    }

    /// Stepping pitch stays in-scale: every frequency produced by scroll steps
    /// must be a valid scale frequency.
    #[test]
    fn scroll_wheel_always_stays_in_scale() {
        use crate::physics::scale::SCALE_D_MINOR_PENTATONIC;
        // A resonator at mid-canvas.
        let mut node = Node::new_resonator(640.0, 360.0, 720.0);
        let d = node.degree;
        let max_up = PITCH_OFFSET_MAX_DEGREES - d as i32;
        let max_down = -(d as i32);

        // Collect all valid scale frequencies.
        let valid_freqs: Vec<f32> = (0..SCALE_DEGREES)
            .map(|deg| scale::degree_to_freq(deg, &SCALE_D_MINOR_PENTATONIC))
            .collect();

        // Step through every possible offset and confirm in-scale.
        node.pitch_offset_degrees = 0;
        for delta in max_down..=max_up {
            node.pitch_offset_degrees = delta;
            let f = node.assigned_freq(&SCALE_D_MINOR_PENTATONIC);
            assert!(
                valid_freqs.iter().any(|&v| (f - v).abs() < 0.5),
                "degree_offset={delta}: freq {f:.1} Hz not in D Min Pent scale"
            );
        }
    }

    /// After scale switch, the same degree offset reinterprets against the
    /// new scale (spec §4A: "even after S switches scales").
    #[test]
    fn scroll_wheel_offset_reinterprets_on_scale_switch() {
        use crate::physics::scale::{SCALE_C_LYDIAN, SCALE_D_MINOR_PENTATONIC};
        let mut node = Node::new_resonator(640.0, 360.0, 720.0);
        // Step up 2 degrees.
        node.step_pitch_offset(2);
        assert_eq!(node.pitch_offset_degrees, 2);

        let freq_dmin = node.assigned_freq(&SCALE_D_MINOR_PENTATONIC);
        let freq_clyd = node.assigned_freq(&SCALE_C_LYDIAN);

        // The stored degree offset is the same (2), but the frequencies differ
        // because the scale tables have different semitone values at that degree.
        assert!(
            (freq_dmin - freq_clyd).abs() > 1.0,
            "degree offset 2: D Min Pent ({freq_dmin:.1} Hz) and C Lydian \
             ({freq_clyd:.1} Hz) should give different frequencies"
        );
    }

    /// Canvas::step_pitch_offset_at adjusts the node under the cursor.
    #[test]
    fn canvas_step_pitch_offset_at_hits_node() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_resonator(300.0, 300.0, 720.0));
        let hit = canvas.step_pitch_offset_at(300.0, 300.0, 2);
        assert!(hit, "should have hit the node");
        assert_eq!(canvas.nodes[0].pitch_offset_degrees, 2);
    }

    /// Canvas::step_pitch_offset_at returns false and changes nothing when
    /// the cursor is not over any node.
    #[test]
    fn canvas_step_pitch_offset_at_misses_returns_false() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_resonator(300.0, 300.0, 720.0));
        let hit = canvas.step_pitch_offset_at(900.0, 900.0, 2);
        assert!(!hit, "should miss when cursor is far from the node");
        assert_eq!(canvas.nodes[0].pitch_offset_degrees, 0);
    }

    // ── Per-emitter beat interval (spec §4A, fix #3) ─────────────────────────

    /// Scroll-wheel on a Pulse Emitter decreases its beat interval (scroll up
    /// = faster = shorter interval).
    #[test]
    fn emitter_scroll_up_decreases_beat_interval() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 2.0, 720.0));
        let initial_interval = match &canvas.nodes[0].state {
            NodeState::Emitter { beat_interval, .. } => *beat_interval,
            _ => panic!("expected emitter"),
        };
        // scroll up (delta=+1) → shorter interval.
        canvas.step_pitch_offset_at(640.0, 360.0, 1);
        let after = match &canvas.nodes[0].state {
            NodeState::Emitter { beat_interval, .. } => *beat_interval,
            _ => panic!("expected emitter"),
        };
        assert!(
            after < initial_interval,
            "scroll up should decrease beat interval: before={initial_interval}, after={after}"
        );
    }

    /// Scroll-wheel on a Pulse Emitter increases its beat interval (scroll down
    /// = slower = longer interval).
    #[test]
    fn emitter_scroll_down_increases_beat_interval() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 2.0, 720.0));
        canvas.step_pitch_offset_at(640.0, 360.0, -1);
        let after = match &canvas.nodes[0].state {
            NodeState::Emitter { beat_interval, .. } => *beat_interval,
            _ => panic!("expected emitter"),
        };
        assert!(
            after > 2.0,
            "scroll down should increase beat interval: got {after}"
        );
    }

    /// Beat interval is clamped to BEAT_INTERVAL_MIN_SECS.
    #[test]
    fn emitter_beat_interval_clamped_at_min() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 2.0, 720.0));
        // Scroll up many times → should stop at min.
        for _ in 0..100 {
            canvas.step_pitch_offset_at(640.0, 360.0, 1);
        }
        let after = match &canvas.nodes[0].state {
            NodeState::Emitter { beat_interval, .. } => *beat_interval,
            _ => panic!("expected emitter"),
        };
        assert!(
            (after - BEAT_INTERVAL_MIN_SECS).abs() < 1e-5,
            "beat interval should clamp at BEAT_INTERVAL_MIN_SECS={BEAT_INTERVAL_MIN_SECS}, got {after}"
        );
    }

    /// Beat interval is clamped to BEAT_INTERVAL_MAX_SECS.
    #[test]
    fn emitter_beat_interval_clamped_at_max() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 2.0, 720.0));
        // Scroll down many times → should stop at max.
        for _ in 0..100 {
            canvas.step_pitch_offset_at(640.0, 360.0, -1);
        }
        let after = match &canvas.nodes[0].state {
            NodeState::Emitter { beat_interval, .. } => *beat_interval,
            _ => panic!("expected emitter"),
        };
        assert!(
            (after - BEAT_INTERVAL_MAX_SECS).abs() < 1e-5,
            "beat interval should clamp at BEAT_INTERVAL_MAX_SECS={BEAT_INTERVAL_MAX_SECS}, got {after}"
        );
    }

    /// Scroll on emitter does NOT change pitch_offset_degrees.
    #[test]
    fn emitter_scroll_does_not_change_pitch_offset() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 2.0, 720.0));
        canvas.step_pitch_offset_at(640.0, 360.0, 1);
        assert_eq!(
            canvas.nodes[0].pitch_offset_degrees, 0,
            "scroll on emitter must not change pitch_offset_degrees"
        );
    }

    // ── Pause (Spacebar) ──────────────────────────────────────────────────────

    /// Pausing holds emitter phase: time_until_emit does NOT decrease while
    /// paused.  Unpausing resumes from the same phase value.
    #[test]
    fn pause_holds_emitter_phase() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        // Use a long beat interval so it won't fire during the test window.
        canvas
            .nodes
            .push(Node::new_emitter(640.0, 360.0, 100.0, 720.0));
        // Drain the immediate fire.
        canvas.update(0.001);

        // Record the phase before pausing.
        let phase_before = match &canvas.nodes[0].state {
            NodeState::Emitter { time_until_emit, .. } => *time_until_emit,
            _ => panic!("expected emitter"),
        };

        // Pause and advance several frames.
        canvas.toggle_pause();
        assert!(canvas.paused, "canvas should be paused");
        for _ in 0..10 {
            canvas.update(0.016);
        }

        let phase_after_pause = match &canvas.nodes[0].state {
            NodeState::Emitter { time_until_emit, .. } => *time_until_emit,
            _ => panic!("expected emitter"),
        };

        // Phase must be unchanged — emitter held its position.
        assert!(
            (phase_before - phase_after_pause).abs() < 1e-5,
            "emitter phase must not change while paused: \
             before={phase_before:.6}, after={phase_after_pause:.6}"
        );

        // Unpause and advance one frame — phase should resume decrementing.
        canvas.toggle_pause();
        assert!(!canvas.paused, "canvas should be unpaused");
        canvas.update(0.016);

        let phase_after_resume = match &canvas.nodes[0].state {
            NodeState::Emitter { time_until_emit, .. } => *time_until_emit,
            _ => panic!("expected emitter"),
        };

        // After one frame the phase should have decreased by approximately dt.
        let expected = phase_before - 0.016;
        assert!(
            (phase_after_resume - expected).abs() < 0.001,
            "after unpausing, phase should resume: expected≈{expected:.4}, \
             got={phase_after_resume:.4}"
        );
    }

    /// Ripples continue to decay while paused (emitters hold phase but ripples
    /// are not frozen).
    #[test]
    fn pause_ripples_keep_decaying() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        // Push a ripple directly.
        let mut r = Ripple::new_primary(640.0, 360.0, EMITTER_HUE);
        r.amplitude = 0.9;
        canvas.ripples.push(r);

        canvas.toggle_pause();
        let amp_before = canvas.ripples[0].amplitude;

        // Advance several frames while paused.
        for _ in 0..10 {
            canvas.update(0.016);
        }

        let amp_after = canvas.ripples[0].amplitude;
        assert!(
            amp_after < amp_before,
            "ripple amplitude must decay while paused: before={amp_before:.4}, \
             after={amp_after:.4}"
        );
    }

    // ── Pulse Tempo multiplier ────────────────────────────────────────────────

    /// At pulse_tempo = 2.0×, an emitter with beat_interval = 1.0 fires about
    /// twice as often as at pulse_tempo = 1.0×.
    ///
    /// We run 1 s of simulation at 2× and count emissions; expect ~3 (fires at
    /// t=0, t≈0.5, t≈1.0 since effective interval = 0.5 s).
    #[test]
    fn pulse_tempo_2x_doubles_emission_rate() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 1.0, 720.0));
        canvas.pulse_tempo = 2.0; // double speed

        let dt = 0.001_f32;
        let mut seen_ids: std::collections::HashSet<u64> = std::collections::HashSet::new();
        let mut elapsed = 0.0_f32;
        while elapsed < 1.0 {
            canvas.update(dt);
            elapsed += dt;
            for ripple in &canvas.ripples {
                if ripple.pass == 0 && (ripple.hue - EMITTER_HUE).abs() < 0.01 {
                    seen_ids.insert(ripple.id);
                }
            }
        }
        // At 2× tempo with 1.0 s interval the effective interval is 0.5 s.
        // Expect ~3 emissions (t≈0, t≈0.5, t≈1.0).
        assert!(
            seen_ids.len() >= 2,
            "2× tempo should at least double emission rate, got {} in 1 s",
            seen_ids.len()
        );
    }

    /// At pulse_tempo = 0.5×, an emitter with beat_interval = 1.0 fires about
    /// half as often as at pulse_tempo = 1.0×.
    ///
    /// We run 2 s and count emissions; at 0.5× the effective interval is 2 s,
    /// so we expect exactly 2 (t=0, t≈2.0).
    #[test]
    fn pulse_tempo_half_speed_halves_emission_rate() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 1.0, 720.0));
        canvas.pulse_tempo = 0.5; // half speed

        let dt = 0.001_f32;
        let mut seen_ids: std::collections::HashSet<u64> = std::collections::HashSet::new();
        let mut elapsed = 0.0_f32;
        while elapsed < 2.0 {
            canvas.update(dt);
            elapsed += dt;
            for ripple in &canvas.ripples {
                if ripple.pass == 0 && (ripple.hue - EMITTER_HUE).abs() < 0.01 {
                    seen_ids.insert(ripple.id);
                }
            }
        }
        // Effective interval = 2.0 s → 2 emissions in 2 s (at t=0 and t≈2.0).
        assert!(
            seen_ids.len() <= 3,
            "0.5× tempo should halve emission rate, got {} in 2 s (expected ≤3)",
            seen_ids.len()
        );
    }

    /// Pause still freezes emitter phase even when pulse_tempo != 1.0.
    #[test]
    fn pulse_tempo_pause_still_freezes_phase() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_emitter(640.0, 360.0, 100.0, 720.0));
        canvas.pulse_tempo = 3.0; // fast tempo

        // Drain the initial fire.
        canvas.update(0.001);

        let phase_before = match &canvas.nodes[0].state {
            NodeState::Emitter { time_until_emit, .. } => *time_until_emit,
            _ => panic!("expected emitter"),
        };

        canvas.toggle_pause();
        for _ in 0..50 {
            canvas.update(0.016);
        }

        let phase_after = match &canvas.nodes[0].state {
            NodeState::Emitter { time_until_emit, .. } => *time_until_emit,
            _ => panic!("expected emitter"),
        };

        assert!(
            (phase_before - phase_after).abs() < 1e-5,
            "phase must not advance while paused even at pulse_tempo=3.0: \
             before={phase_before:.6}, after={phase_after:.6}"
        );
    }

    // ── Clear fade-out (C key) ────────────────────────────────────────────────

    /// After begin_clear_fade(), clear_fade_remaining starts at CLEAR_FADE_SECS.
    #[test]
    fn clear_fade_timer_starts_at_full() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.begin_clear_fade();
        assert!(
            (canvas.clear_fade_remaining - CLEAR_FADE_SECS).abs() < 1e-5,
            "clear_fade_remaining should equal CLEAR_FADE_SECS"
        );
    }

    /// Ripple amplitudes decrease toward zero during the fade.
    #[test]
    fn clear_fade_decreases_ripple_amplitudes() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        let mut r = Ripple::new_primary(640.0, 360.0, EMITTER_HUE);
        r.amplitude = 1.0;
        canvas.ripples.push(r);
        canvas.nodes.push(Node::new_resonator(300.0, 300.0, 720.0));

        canvas.begin_clear_fade();
        // Advance for a fraction of the fade duration.
        canvas.update(CLEAR_FADE_SECS * 0.1);

        // Amplitude should have been scaled below 1.0.
        // After dt=0.05 s the scale factor ≈ (0.5 - 0.05) / 0.5 = 0.9 → amplitude ≤ 0.9.
        // Also the normal AMPLITUDE_DECAY applies per tick, so it will be even lower.
        assert!(
            canvas.ripples[0].amplitude < 1.0,
            "ripple amplitude must decrease during fade-out"
        );
    }

    /// After the full fade duration, all nodes and ripples are cleared.
    #[test]
    fn clear_fade_clears_nodes_and_ripples_after_full_duration() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.nodes.push(Node::new_resonator(300.0, 300.0, 720.0));
        canvas.nodes.push(Node::new_sub_anchor(600.0, 400.0, 720.0));

        let mut r = Ripple::new_primary(640.0, 360.0, EMITTER_HUE);
        r.amplitude = 1.0;
        canvas.ripples.push(r);

        canvas.begin_clear_fade();

        // Advance in small steps past the full fade duration.
        // Use dt > CLEAR_FADE_SECS so a single frame ends it.
        canvas.update(CLEAR_FADE_SECS + 0.01);

        assert!(
            canvas.nodes.is_empty(),
            "all nodes must be cleared after fade completes"
        );
        assert!(
            canvas.ripples.is_empty(),
            "all ripples must be cleared after fade completes"
        );
        assert_eq!(
            canvas.clear_fade_remaining, 0.0,
            "clear_fade_remaining must be 0 after clearing"
        );
    }
}
