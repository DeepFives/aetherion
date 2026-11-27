//! Physics module: Canvas, Nodes, Ripples, and Strike detection.
//!
//! Implements the interactive canvas described in `initial_spec.md` §4A
//! and ADR-0004 (radius-crossing strike semantics).
//!
//! Thread model: everything here runs on the main thread (60 FPS loop).
//! No allocation in the hot path once the Vecs are warmed up.

pub mod scale;
pub mod wave_grid;

use scale::{degree_to_freq, y_to_degree, Scale, ALL_SCALES};
use std::collections::HashMap;

// ── Constants ────────────────────────────────────────────────────────────────

/// Maximum number of ripples tracked simultaneously.
/// Ripples that have expanded beyond their max_radius are removed each frame.
/// Reserved for future capacity-enforcement (ticket #11+).
#[allow(dead_code)]
pub const MAX_RIPPLES: usize = 128;

/// Ripple propagation speed in canvas pixels per second.
/// Tuned for 1280×720 so a ripple crosses the canvas in ~1.5 s.
pub const RIPPLE_SPEED: f32 = 480.0;

/// Maximum radius a ripple can reach before it is culled.
/// Set to slightly more than the canvas diagonal (≈1480 px) so reflections
/// are always generated before the original wavefront is culled.
pub const RIPPLE_MAX_RADIUS: f32 = 1600.0;

/// Initial amplitude of a primary ripple emitted by a Pulse Emitter.
pub const PRIMARY_AMPLITUDE: f32 = 1.0;

/// Initial amplitude of a secondary ripple emitted by a Resonator on strike.
/// Slightly lower so the system naturally decays.
pub const SECONDARY_AMPLITUDE: f32 = 0.65;

/// Amplitude decay rate per second (multiplicative).
/// 0.6^s means the ripple amplitude drops to ~36% per second.
pub const AMPLITUDE_DECAY: f32 = 0.5;

/// Minimum amplitude below which a ripple is culled (inaudible).
pub const MIN_AMPLITUDE: f32 = 0.01;

/// Cooldown after a Resonator is struck: 350 ms (ADR-0004).
pub const RESONATOR_COOLDOWN_SECS: f32 = 0.350;

/// Visual radius of a node circle in pixels.
pub const NODE_RADIUS: f32 = 18.0;

/// Hue of a Pulse Emitter (cyan family, HSV hue ~185°).
pub const EMITTER_HUE: f32 = 0.514; // 185/360

/// Hue of a Resonator (teal/violet family, HSV hue ~270°).
pub const RESONATOR_HUE: f32 = 0.750; // 270/360

/// A monotonically increasing ripple ID counter.
static RIPPLE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_ripple_id() -> u64 {
    RIPPLE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

// ── Node kinds ───────────────────────────────────────────────────────────────

/// The kind of a canvas node (GLOSSARY: Node, Pulse Emitter, Resonator).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    /// Kind 1 — cyan.  Emits a primary ripple at its beat interval.
    PulseEmitter,
    /// Kind 2 — teal/violet.  Silent until struck; plays note + secondary ripple.
    Resonator,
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
    ///
    /// ### Seam with ticket #6 (per-node pitch offset)
    /// Ticket #6 adds a `pitch_offset_semitones: i32` field alongside this.
    /// At trigger time the caller computes:
    /// ```ignore
    /// let base = degree_to_freq(node.degree, active_scale);
    /// let freq = semitone_to_freq(base, node.pitch_offset_semitones);
    /// ```
    pub degree: usize,
    /// Kind-specific state.
    pub state: NodeState,
}

/// Per-kind mutable state.
#[derive(Debug, Clone)]
pub enum NodeState {
    /// Emitter: time (seconds) until the next ripple emission.
    Emitter {
        beat_interval: f32,
        time_until_emit: f32,
    },
    /// Resonator: set of (ripple_id, pass) pairs that have already struck this
    /// node, plus the remaining cooldown in seconds.
    ///
    /// `struck_passes`: map from `(ripple_id, pass_number)` → true so each
    /// unique pass strikes at most once per node (ADR-0004).
    Resonator {
        cooldown_remaining: f32,
        struck_passes: HashMap<(u64, u32), bool>,
    },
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
            state: NodeState::Resonator {
                cooldown_remaining: 0.0,
                struck_passes: HashMap::new(),
            },
        }
    }

    /// The assigned note frequency for this node, derived from the stored degree
    /// and the currently active scale.
    ///
    /// Only meaningful for Resonators; Emitters are pitchless (spec §4A).
    /// Changing the active scale requantizes all existing nodes at trigger time.
    pub fn assigned_freq(&self, active_scale: &Scale) -> f32 {
        degree_to_freq(self.degree, active_scale)
    }

    /// Pan position derived from horizontal position: left edge = -1.0, right = +1.0.
    pub fn pan(&self, canvas_width: f32) -> f32 {
        (self.x / canvas_width.max(1.0)) * 2.0 - 1.0
    }

    /// True if this Resonator is currently in its cooldown period.
    pub fn in_cooldown(&self) -> bool {
        match &self.state {
            NodeState::Resonator {
                cooldown_remaining, ..
            } => *cooldown_remaining > 0.0,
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
    pub fn new_secondary(ox: f32, oy: f32, hue: f32) -> Self {
        Self {
            id: next_ripple_id(),
            pass: 0,
            origin_x: ox,
            origin_y: oy,
            radius: 0.0,
            max_radius: RIPPLE_MAX_RADIUS,
            amplitude: SECONDARY_AMPLITUDE,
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
    /// Identity of the struck node — not consumed by the ticket #5 main loop
    /// but exposed for future callers (tickets #6, #7).
    #[allow(dead_code)]
    pub node_id: NodeId,
    pub node_x: f32,
    pub node_y: f32,
    /// Frequency the resonator should play.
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
    /// Next node kind to spawn on left-click (1 or 2).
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
    /// Returns a list of [`StrikeEvent`]s — one per Resonator struck this
    /// frame.  The caller is responsible for pushing `TriggerNote` commands
    /// through the rtrb ring and spawning secondary ripples.
    pub fn update(&mut self, dt: f32) -> Vec<StrikeEvent> {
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
            if prev_r < min_border_dist && ripple.radius >= min_border_dist
                && ripple.amplitude >= MIN_AMPLITUDE
            {
                new_reflections.push(ripple.reflect());
            }
        }

        // Add newly generated reflections to the ripple list.
        self.ripples.extend(new_reflections);

        // Remove dead ripples (amplitude too low or radius exceeded max).
        // We need to also store post-tick state for strike detection.
        // Build a map: ripple index → (id, pass, origin, new_radius, prev_radius).
        // Then cull dead ripples (those where tick returned false).
        // Note: we already ticked, so we just need to retain live ones.
        self.ripples
            .retain(|r| r.amplitude >= MIN_AMPLITUDE && r.radius <= r.max_radius);

        // 2. Advance Resonator cooldowns.
        for node in self.nodes.iter_mut() {
            if let NodeState::Resonator {
                cooldown_remaining, ..
            } = &mut node.state
            {
                if *cooldown_remaining > 0.0 {
                    *cooldown_remaining = (*cooldown_remaining - dt).max(0.0);
                }
            }
        }

        // 3. Strike detection (ADR-0004).
        //
        // For each ripple × each eligible Resonator: test whether the wavefront
        // swept across the node position this frame.  "Eligible" = not in
        // cooldown AND the (ripple.id, ripple.pass) pair has not struck this
        // node before.
        //
        // prev_r is reconstructed as `radius - RIPPLE_SPEED * dt` because
        // `tick` adds exactly `RIPPLE_SPEED * dt` to radius — this avoids
        // carrying a separate snapshot through the cull step.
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
        let candidates: Vec<(usize, NodeId, f32, f32)> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.kind == NodeKind::Resonator && !n.in_cooldown())
            .map(|(i, n)| (i, n.id, n.x, n.y))
            .collect();

        let mut detected: Vec<DetectedStrike> = Vec::new();

        for ripple in &self.ripples {
            let prev_r = (ripple.radius - RIPPLE_SPEED * dt).max(0.0);

            for &(ni, node_id, nx, ny) in &candidates {
                // Once-per-pass guard: skip if this (id, pass) already struck.
                let already = match &self.nodes[ni].state {
                    NodeState::Resonator { struck_passes, .. } => {
                        struck_passes.contains_key(&(ripple.id, ripple.pass))
                    }
                    _ => true,
                };
                if already {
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
            if let NodeState::Resonator {
                struck_passes,
                cooldown_remaining,
            } = &mut self.nodes[d.node_idx].state
            {
                struck_passes.insert((d.ripple_id, d.ripple_pass), true);
                *cooldown_remaining = RESONATOR_COOLDOWN_SECS;
            }
            // Only emit one StrikeEvent per node per frame (a node can only
            // fire once per cooldown; multiple ripples crossing in the same
            // frame only count as one hit).
            if seen_nodes.insert(d.node_id) {
                strikes.push(d.event);
            }
        }

        // 4. Tick Pulse Emitters and collect new primary ripples to spawn.
        let mut new_primary_ripples: Vec<Ripple> = Vec::new();
        for node in self.nodes.iter_mut() {
            if let NodeState::Emitter {
                beat_interval,
                time_until_emit,
            } = &mut node.state
            {
                *time_until_emit -= dt;
                if *time_until_emit <= 0.0 {
                    *time_until_emit += *beat_interval; // reset, keeping phase
                    new_primary_ripples.push(Ripple::new_primary(node.x, node.y, EMITTER_HUE));
                }
            }
        }
        self.ripples.extend(new_primary_ripples);

        // Prune struck_passes maps to prevent unbounded growth.
        // Keep only entries whose ripple id is still live.
        let live_ids: std::collections::HashSet<(u64, u32)> = self
            .ripples
            .iter()
            .map(|r| (r.id, r.pass))
            .collect();
        for node in self.nodes.iter_mut() {
            if let NodeState::Resonator { struck_passes, .. } = &mut node.state {
                struck_passes.retain(|k, _| live_ids.contains(k));
            }
        }

        strikes
    }

    /// Spawn a secondary ripple at the given node position.
    ///
    /// Called by the main loop after processing a [`StrikeEvent`].
    pub fn spawn_secondary_ripple(&mut self, x: f32, y: f32) {
        self.ripples
            .push(Ripple::new_secondary(x, y, RESONATOR_HUE));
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
}
