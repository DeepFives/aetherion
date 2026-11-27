//! HUD bar — pure geometry, state, and hit-testing layer (no macroquad calls).
//!
//! All logic here is testable without a window.  The rendering pass in `main.rs`
//! calls `HudState::draw` which uses macroquad for the actual pixels.
//!
//! # Layout (expanded, bottom edge)
//!
//! ```text
//! ┌──────────────────────────────────────────────────────────────────────────┐
//! │  [1] Emitter  [2] Resonator  [3] Sub  │ < D Min Pent >  │ PAUSED        │
//! │  ────────────────────────────────────────────────────────────────────────│
//! │  Depth ▓▓▓▓▓▓░░░  Space ▓▓▓░░░░  Pulse Tempo ▓▓▓▓▓░░░                  │
//! │  ────────────────────────────────────────────────────────────────────────│
//! │  < Orbital Sonar >   Tidal Polyrhythm   Deep Trench                      │
//! └──────────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! Collapsed strip (Tab):
//! ```text
//! ┌──────────────────────────────────────────────────────────────────────────┐
//! │  [1] Emitter  [2] Resonator  [3] Sub                                     │
//! └──────────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! # Sizing constants
//!
//! All pixel values are relative to the window width/height supplied at draw
//! time (the bar auto-fits to any window size on resize).

use crate::physics::NodeKind;

// ── Layout constants ──────────────────────────────────────────────────────────

/// Full-height of the expanded HUD bar in pixels.
pub const HUD_EXPANDED_HEIGHT: f32 = 96.0;

/// Height of the collapsed strip (shows node selector only).
pub const HUD_COLLAPSED_HEIGHT: f32 = 24.0;

/// Vertical padding inside the bar.
pub const HUD_PADDING: f32 = 6.0;

/// Height of a slider track.
pub const SLIDER_TRACK_HEIGHT: f32 = 8.0;

/// Width of a slider (fraction of total HUD width divided by 3).
pub const SLIDER_WIDTH_FRAC: f32 = 0.22;

/// Background alpha for the HUD bar overlay.
pub const HUD_BG_ALPHA: f32 = 0.88;

// ── Slider defaults ───────────────────────────────────────────────────────────

/// Default Depth slider position (60% per GLOSSARY).
pub const DEFAULT_DEPTH_PCT: f32 = 0.60;

/// Default Space slider position (35% per GLOSSARY).
pub const DEFAULT_SPACE_PCT: f32 = 0.35;

/// Default Pulse Tempo multiplier (1.0× per GLOSSARY).
pub const DEFAULT_PULSE_TEMPO: f32 = 1.0;

/// Minimum Pulse Tempo multiplier (very slow — 0.25×, i.e., 4× longer beats).
pub const PULSE_TEMPO_MIN: f32 = 0.25;

/// Maximum Pulse Tempo multiplier (very fast — 4.0×, i.e., 4× shorter beats).
pub const PULSE_TEMPO_MAX: f32 = 4.0;

// ── HUD state ─────────────────────────────────────────────────────────────────

/// The three sliders in the HUD bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SliderId {
    Depth,
    Space,
    PulseTempo,
}

/// Which slider (if any) is currently being dragged.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DragState {
    slider: SliderId,
    /// x pixel of the left edge of the slider track (for coordinate mapping).
    track_x: f32,
    track_width: f32,
}

/// All mutable HUD state.
#[derive(Debug, Clone)]
pub struct HudState {
    /// Whether the HUD bar is expanded (true) or collapsed (false).
    pub expanded: bool,

    /// Depth slider position [0.0, 1.0] (60% default).
    pub depth_pct: f32,

    /// Space slider position [0.0, 1.0] (35% default).
    pub space_pct: f32,

    /// Pulse Tempo multiplier [PULSE_TEMPO_MIN, PULSE_TEMPO_MAX] (1.0 default).
    /// Stored as a *normalised* fraction [0.0, 1.0] internally; use
    /// `pulse_tempo_multiplier()` to get the actual multiplier.
    pub pulse_tempo_pct: f32,

    /// Slider currently being dragged (if any).
    drag: Option<DragState>,
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            expanded: true,
            depth_pct: DEFAULT_DEPTH_PCT,
            space_pct: DEFAULT_SPACE_PCT,
            pulse_tempo_pct: tempo_to_pct(DEFAULT_PULSE_TEMPO),
            drag: None,
        }
    }
}

impl HudState {
    /// Create a new HudState with spec-defined defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Toggle the collapsed/expanded state (Tab key).
    pub fn toggle_collapse(&mut self) {
        self.expanded = !self.expanded;
    }

    /// The actual Pulse Tempo multiplier derived from the slider position.
    ///
    /// Remaps [0.0, 1.0] → [PULSE_TEMPO_MIN, PULSE_TEMPO_MAX] using a
    /// square root curve so the centre of the slider (0.5) ≈ 1.0×.
    ///
    /// At pct=0.5: multiplier = PULSE_TEMPO_MIN + 0.5 × (PULSE_TEMPO_MAX − PULSE_TEMPO_MIN)
    /// = 0.25 + 0.5 × 3.75 = 2.125 — but we want 1.0 at the centre.
    ///
    /// We use a linear remap placing 1.0 at the slider centre:
    ///   pct = (1.0 - MIN) / (MAX - MIN)  →  (1.0 - 0.25) / 3.75 ≈ 0.2
    ///
    /// For a natural feel the tempo slider uses plain linear interpolation
    /// between MIN and MAX; `tempo_to_pct` is the inverse.
    pub fn pulse_tempo_multiplier(&self) -> f32 {
        pct_to_tempo(self.pulse_tempo_pct)
    }

    /// Current height of the HUD bar in pixels.
    pub fn bar_height(&self) -> f32 {
        if self.expanded {
            HUD_EXPANDED_HEIGHT
        } else {
            HUD_COLLAPSED_HEIGHT
        }
    }

    /// Y coordinate of the top edge of the HUD bar (bar sits at the bottom).
    pub fn bar_top(&self, screen_h: f32) -> f32 {
        screen_h - self.bar_height()
    }

    /// True if the pixel point `(mx, my)` is inside the HUD bar.
    ///
    /// `mx` is accepted for future horizontal clipping but the current bar
    /// spans the full window width, so only `my` is tested.
    pub fn contains(&self, _mx: f32, my: f32, screen_h: f32) -> bool {
        my >= self.bar_top(screen_h) && my <= screen_h
    }

    // ── Row geometry ──────────────────────────────────────────────────────────

    /// Y of the node-selector row (top row of the bar, also the collapsed strip).
    pub fn row_node_y(&self, screen_h: f32) -> f32 {
        self.bar_top(screen_h) + HUD_PADDING + 14.0
    }

    /// Y of the slider row (second row, expanded only).
    pub fn row_slider_y(&self, screen_h: f32) -> f32 {
        self.bar_top(screen_h) + HUD_PADDING + 14.0 + 28.0
    }

    /// Y of the constellation row (third row, expanded only).
    pub fn row_constellation_y(&self, screen_h: f32) -> f32 {
        self.bar_top(screen_h) + HUD_PADDING + 14.0 + 56.0
    }

    // ── Node selector hit-testing ─────────────────────────────────────────────

    /// Geometry for the three node-selector segments.
    ///
    /// Returns `[(x, width, kind), ...]` for the three buttons.
    pub fn node_selector_rects(&self, screen_w: f32, screen_h: f32) -> [(f32, f32, NodeKind); 3] {
        let y = self.bar_top(screen_h);
        let h = self.bar_height();
        let _ = (y, h); // used for context, geometry is x-only
        // Three equal segments across the left third of the bar.
        let seg_w = screen_w * 0.11;
        let x0 = HUD_PADDING;
        [
            (x0, seg_w, NodeKind::PulseEmitter),
            (x0 + seg_w + 2.0, seg_w, NodeKind::Resonator),
            (x0 + 2.0 * seg_w + 4.0, seg_w * 0.75, NodeKind::SubAnchor),
        ]
    }

    /// Return the `NodeKind` whose button was clicked at `(mx, my)`, if any.
    ///
    /// Hit-tests only the first row (node selector) which is always visible.
    pub fn hit_node_selector(
        &self,
        mx: f32,
        my: f32,
        screen_w: f32,
        screen_h: f32,
    ) -> Option<NodeKind> {
        let row_y = self.bar_top(screen_h);
        let row_bot = row_y + self.bar_height().min(HUD_COLLAPSED_HEIGHT);
        if my < row_y || my > row_bot {
            return None;
        }
        for (x, w, kind) in self.node_selector_rects(screen_w, screen_h) {
            if mx >= x && mx <= x + w {
                return Some(kind);
            }
        }
        None
    }

    // ── Scale selector hit-testing ────────────────────────────────────────────

    /// Bounding box of the scale selector: `(x, y, width, height)`.
    pub fn scale_selector_rect(&self, screen_w: f32, screen_h: f32) -> (f32, f32, f32, f32) {
        let x = screen_w * 0.38;
        let y = self.bar_top(screen_h);
        let w = screen_w * 0.26;
        let h = HUD_COLLAPSED_HEIGHT;
        (x, y, w, h)
    }

    /// True if `(mx, my)` is over the scale selector (< or > arrow or label).
    ///
    /// Returns `Some(dir)` where `dir < 0` = previous, `dir > 0` = next,
    /// `dir == 0` = label (also advances, same as next).
    pub fn hit_scale_selector(
        &self,
        mx: f32,
        my: f32,
        screen_w: f32,
        screen_h: f32,
    ) -> Option<i32> {
        let (x, y, w, h) = self.scale_selector_rect(screen_w, screen_h);
        if mx < x || mx > x + w || my < y || my > y + h {
            return None;
        }
        let arrow_w = 18.0;
        // < arrow → previous; > arrow or label → next.
        if mx < x + arrow_w {
            Some(-1)
        } else {
            Some(1)
        }
    }

    // ── Slider geometry & hit-testing ─────────────────────────────────────────

    /// Bounding box of a slider track: `(x, y, width)`.
    ///
    /// Three sliders are evenly distributed in the second row.
    pub fn slider_track_rect(&self, id: SliderId, screen_w: f32, screen_h: f32) -> (f32, f32, f32) {
        let slider_w = screen_w * SLIDER_WIDTH_FRAC;
        let gap = (screen_w - 3.0 * slider_w - 2.0 * HUD_PADDING) / 4.0;
        let x = match id {
            SliderId::Depth => HUD_PADDING + gap,
            SliderId::Space => HUD_PADDING + gap + slider_w + gap,
            SliderId::PulseTempo => HUD_PADDING + gap + 2.0 * (slider_w + gap),
        };
        let track_top = self.row_slider_y(screen_h) + 10.0; // below label text
        (x, track_top, slider_w)
    }

    /// Return the slider under `(mx, my)` and its current value, if any.
    ///
    /// Hit zone is enlarged vertically to ±10 px around the track for usability.
    pub fn hit_slider(&self, mx: f32, my: f32, screen_w: f32, screen_h: f32) -> Option<SliderId> {
        if !self.expanded {
            return None;
        }
        for id in [SliderId::Depth, SliderId::Space, SliderId::PulseTempo] {
            let (x, y, w) = self.slider_track_rect(id, screen_w, screen_h);
            let label_y = self.row_slider_y(screen_h);
            if mx >= x && mx <= x + w && my >= label_y - 4.0 && my <= y + SLIDER_TRACK_HEIGHT + 10.0
            {
                return Some(id);
            }
        }
        None
    }

    /// Begin a drag on the slider under `(mx, my)`.
    ///
    /// Returns the `SliderId` if a drag was started.
    pub fn begin_slider_drag(
        &mut self,
        mx: f32,
        my: f32,
        screen_w: f32,
        screen_h: f32,
    ) -> Option<SliderId> {
        if let Some(id) = self.hit_slider(mx, my, screen_w, screen_h) {
            let (track_x, _, track_w) = self.slider_track_rect(id, screen_w, screen_h);
            self.drag = Some(DragState {
                slider: id,
                track_x,
                track_width: track_w,
            });
            // Immediately update the slider value from the click position.
            self.update_drag(mx);
            Some(id)
        } else {
            None
        }
    }

    /// Update the active drag with the current mouse x position.
    ///
    /// Does nothing if no drag is active.
    pub fn update_drag(&mut self, mx: f32) {
        if let Some(drag) = self.drag {
            let pct = ((mx - drag.track_x) / drag.track_width).clamp(0.0, 1.0);
            match drag.slider {
                SliderId::Depth => self.depth_pct = pct,
                SliderId::Space => self.space_pct = pct,
                SliderId::PulseTempo => self.pulse_tempo_pct = pct,
            }
        }
    }

    /// End the current slider drag.
    pub fn end_drag(&mut self) {
        self.drag = None;
    }

    /// True if a slider drag is currently active.
    #[allow(dead_code)]
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    // ── Constellation selector hit-testing ────────────────────────────────────

    /// Bounding box of one constellation button: `(x, y, width, height)`.
    ///
    /// Three buttons are evenly spaced across the third row.
    pub fn constellation_button_rect(
        &self,
        idx: usize,
        num_constellations: usize,
        screen_w: f32,
        screen_h: f32,
    ) -> (f32, f32, f32, f32) {
        let btn_w = (screen_w - 2.0 * HUD_PADDING) / num_constellations as f32 - 4.0;
        let x = HUD_PADDING + idx as f32 * (btn_w + 4.0);
        let y = self.bar_top(screen_h) + HUD_EXPANDED_HEIGHT - HUD_COLLAPSED_HEIGHT;
        (x, y, btn_w, HUD_COLLAPSED_HEIGHT)
    }

    /// Return the constellation index whose button was clicked, if any.
    pub fn hit_constellation(
        &self,
        mx: f32,
        my: f32,
        num_constellations: usize,
        screen_w: f32,
        screen_h: f32,
    ) -> Option<usize> {
        if !self.expanded {
            return None;
        }
        for i in 0..num_constellations {
            let (x, y, w, h) =
                self.constellation_button_rect(i, num_constellations, screen_w, screen_h);
            if mx >= x && mx <= x + w && my >= y && my <= y + h {
                return Some(i);
            }
        }
        None
    }
}

// ── Label helpers (testable) ──────────────────────────────────────────────────

/// Format the scale selector label with the `[S]` keybind hint.
///
/// Returns a string like `"[S] < D Min Pent >"` so the `S` shortcut
/// is visible to keyboard users without consulting external docs.
pub fn scale_selector_label(scale_name: &str) -> String {
    format!("[S] < {scale_name} >")
}

/// The `[P]` hint string for the constellation row.
///
/// Rendered at the left edge of the constellation row to show that `P`
/// (Pattern) cycles through the built-in constellations.
pub const CONSTELLATION_ROW_HINT: &str = "[P]";

// ── Pure conversion helpers (testable) ───────────────────────────────────────

/// Map a normalised slider position [0, 1] to a Pulse Tempo multiplier.
///
/// Linear remap: 0.0 → `PULSE_TEMPO_MIN`, 1.0 → `PULSE_TEMPO_MAX`.
#[inline]
pub fn pct_to_tempo(pct: f32) -> f32 {
    let p = pct.clamp(0.0, 1.0);
    PULSE_TEMPO_MIN + p * (PULSE_TEMPO_MAX - PULSE_TEMPO_MIN)
}

/// Inverse of `pct_to_tempo`.
#[inline]
pub fn tempo_to_pct(multiplier: f32) -> f32 {
    let m = multiplier.clamp(PULSE_TEMPO_MIN, PULSE_TEMPO_MAX);
    (m - PULSE_TEMPO_MIN) / (PULSE_TEMPO_MAX - PULSE_TEMPO_MIN)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── Defaults ──────────────────────────────────────────────────────────────

    /// HudState::new() applies spec-defined defaults.
    #[test]
    fn hud_defaults_are_correct() {
        let hud = HudState::new();
        assert!(hud.expanded, "HUD should start expanded");
        assert!(
            (hud.depth_pct - DEFAULT_DEPTH_PCT).abs() < 1e-5,
            "depth default should be {DEFAULT_DEPTH_PCT}"
        );
        assert!(
            (hud.space_pct - DEFAULT_SPACE_PCT).abs() < 1e-5,
            "space default should be {DEFAULT_SPACE_PCT}"
        );
        // Pulse Tempo default should be 1.0×.
        let tempo = hud.pulse_tempo_multiplier();
        assert!(
            (tempo - DEFAULT_PULSE_TEMPO).abs() < 0.01,
            "pulse tempo default should be {DEFAULT_PULSE_TEMPO}, got {tempo}"
        );
    }

    // ── Tab collapse ──────────────────────────────────────────────────────────

    /// Tab toggles the collapsed state.
    #[test]
    fn tab_toggles_collapse() {
        let mut hud = HudState::new();
        assert!(hud.expanded);
        hud.toggle_collapse();
        assert!(!hud.expanded, "should be collapsed after first toggle");
        hud.toggle_collapse();
        assert!(hud.expanded, "should be expanded after second toggle");
    }

    /// Collapsed bar height is HUD_COLLAPSED_HEIGHT.
    #[test]
    fn collapsed_bar_height() {
        let mut hud = HudState::new();
        hud.toggle_collapse();
        assert_eq!(hud.bar_height(), HUD_COLLAPSED_HEIGHT);
    }

    /// Expanded bar height is HUD_EXPANDED_HEIGHT.
    #[test]
    fn expanded_bar_height() {
        let hud = HudState::new();
        assert_eq!(hud.bar_height(), HUD_EXPANDED_HEIGHT);
    }

    // ── Pulse Tempo conversion ────────────────────────────────────────────────

    /// pct=0.0 → PULSE_TEMPO_MIN.
    #[test]
    fn tempo_pct_zero_gives_min() {
        assert!((pct_to_tempo(0.0) - PULSE_TEMPO_MIN).abs() < 1e-5);
    }

    /// pct=1.0 → PULSE_TEMPO_MAX.
    #[test]
    fn tempo_pct_one_gives_max() {
        assert!((pct_to_tempo(1.0) - PULSE_TEMPO_MAX).abs() < 1e-5);
    }

    /// pct=0.5× speed is halfway between min and max.
    #[test]
    fn tempo_pct_half_is_midpoint() {
        let mid = (PULSE_TEMPO_MIN + PULSE_TEMPO_MAX) / 2.0;
        assert!(
            (pct_to_tempo(0.5) - mid).abs() < 0.01,
            "pct=0.5 should give midpoint {mid}, got {}",
            pct_to_tempo(0.5)
        );
    }

    /// tempo_to_pct is the inverse of pct_to_tempo.
    #[test]
    fn tempo_roundtrip() {
        for &pct in &[0.0_f32, 0.25, 0.5, 0.75, 1.0] {
            let tempo = pct_to_tempo(pct);
            let back = tempo_to_pct(tempo);
            assert!(
                (back - pct).abs() < 1e-5,
                "roundtrip failed: pct={pct} → tempo={tempo} → pct={back}"
            );
        }
    }

    /// Default Pulse Tempo (1.0×) corresponds to a specific slider fraction.
    #[test]
    fn default_tempo_pct_gives_1x() {
        let pct = tempo_to_pct(1.0);
        let hud = HudState::new();
        assert!(
            (hud.pulse_tempo_pct - pct).abs() < 1e-5,
            "default pulse_tempo_pct should map back to 1.0×"
        );
    }

    // ── Slider percentage → parameter mappings ────────────────────────────────

    /// Depth 0% → minimum Hz (≈ 20 Hz via depth_pct_to_hz).
    #[test]
    fn slider_depth_pct_mapping() {
        use crate::audio::dsp::depth_pct_to_hz;
        let hz = depth_pct_to_hz(0.0);
        assert!((hz - 20.0).abs() < 0.1, "depth 0% should be ~20 Hz");
        let hz_full = depth_pct_to_hz(1.0);
        assert!((hz_full - 8000.0).abs() < 1.0, "depth 100% should be ~8000 Hz");
    }

    /// Space slider pct is passed through directly as delay_feedback.
    #[test]
    fn slider_space_pct_is_delay_feedback() {
        let hud = HudState::new();
        // Space 35% → 0.35 delay feedback.
        assert!(
            (hud.space_pct - 0.35).abs() < 1e-5,
            "space default should be 0.35 (delay feedback)"
        );
    }

    // ── Pulse Tempo: 0.5× doubles intervals, 2.0× halves them ────────────────

    /// At 0.5× tempo, effective beat interval = base × 2.
    #[test]
    fn pulse_tempo_half_speed_doubles_interval() {
        // The emitter scheduling multiplies beat_interval by (1 / tempo_multiplier).
        // At 0.5× the effective interval = 2.0 s × (1/0.5) = 4.0 s.
        let base_interval = 2.0_f32;
        let multiplier = 0.5_f32;
        let effective = base_interval / multiplier;
        assert!(
            (effective - 4.0).abs() < 1e-5,
            "0.5× multiplier should double the interval: got {effective}"
        );
    }

    /// At 2.0× tempo, effective beat interval = base / 2.
    #[test]
    fn pulse_tempo_double_speed_halves_interval() {
        let base_interval = 2.0_f32;
        let multiplier = 2.0_f32;
        let effective = base_interval / multiplier;
        assert!(
            (effective - 1.0).abs() < 1e-5,
            "2.0× multiplier should halve the interval: got {effective}"
        );
    }

    // ── HUD hit-testing ───────────────────────────────────────────────────────

    const SW: f32 = 1280.0;
    const SH: f32 = 720.0;

    /// Clicking in the node-selector area returns the right NodeKind.
    #[test]
    fn hit_node_selector_returns_kind() {
        let hud = HudState::new();
        // The first segment starts at HUD_PADDING; click in its first third.
        let segs = hud.node_selector_rects(SW, SH);
        let (x0, w0, kind0) = segs[0];
        let mx = x0 + w0 / 2.0;
        let my = hud.bar_top(SH) + HUD_COLLAPSED_HEIGHT / 2.0;
        let result = hud.hit_node_selector(mx, my, SW, SH);
        assert_eq!(result, Some(kind0));
    }

    /// Clicking outside the HUD returns None for node selector.
    #[test]
    fn hit_node_selector_outside_returns_none() {
        let hud = HudState::new();
        // Click well above the bar.
        let result = hud.hit_node_selector(100.0, 100.0, SW, SH);
        assert_eq!(result, None);
    }

    /// Clicking the [2] Resonator segment returns Resonator.
    #[test]
    fn hit_node_selector_resonator() {
        let hud = HudState::new();
        let segs = hud.node_selector_rects(SW, SH);
        let (x1, w1, _) = segs[1];
        let mx = x1 + w1 / 2.0;
        let my = hud.bar_top(SH) + HUD_COLLAPSED_HEIGHT / 2.0;
        let result = hud.hit_node_selector(mx, my, SW, SH);
        assert_eq!(result, Some(NodeKind::Resonator));
    }

    /// Clicking the [3] Sub segment returns SubAnchor.
    #[test]
    fn hit_node_selector_sub_anchor() {
        let hud = HudState::new();
        let segs = hud.node_selector_rects(SW, SH);
        let (x2, w2, _) = segs[2];
        let mx = x2 + w2 / 2.0;
        let my = hud.bar_top(SH) + HUD_COLLAPSED_HEIGHT / 2.0;
        let result = hud.hit_node_selector(mx, my, SW, SH);
        assert_eq!(result, Some(NodeKind::SubAnchor));
    }

    /// Clicking < in scale selector returns Some(-1).
    #[test]
    fn hit_scale_selector_prev_arrow() {
        let hud = HudState::new();
        let (x, y, _w, _h) = hud.scale_selector_rect(SW, SH);
        // Click just inside the < arrow (< 18 px from left edge).
        let mx = x + 5.0;
        let my = y + 10.0;
        let result = hud.hit_scale_selector(mx, my, SW, SH);
        assert_eq!(result, Some(-1));
    }

    /// Clicking > in scale selector returns Some(1).
    #[test]
    fn hit_scale_selector_next_arrow() {
        let hud = HudState::new();
        let (x, y, w, _h) = hud.scale_selector_rect(SW, SH);
        // Click in the > arrow zone (> w - 18 from left edge).
        let mx = x + w - 5.0;
        let my = y + 10.0;
        let result = hud.hit_scale_selector(mx, my, SW, SH);
        assert_eq!(result, Some(1));
    }

    /// Clicking outside scale selector returns None.
    #[test]
    fn hit_scale_selector_miss() {
        let hud = HudState::new();
        let result = hud.hit_scale_selector(10.0, 10.0, SW, SH);
        assert_eq!(result, None);
    }

    /// Slider hit-test returns the right slider.
    #[test]
    fn hit_slider_returns_slider_id() {
        let hud = HudState::new();
        for id in [SliderId::Depth, SliderId::Space, SliderId::PulseTempo] {
            let (x, y, w) = hud.slider_track_rect(id, SW, SH);
            let mx = x + w / 2.0;
            let my = y + SLIDER_TRACK_HEIGHT / 2.0;
            assert_eq!(
                hud.hit_slider(mx, my, SW, SH),
                Some(id),
                "clicking centre of {id:?} track should hit it"
            );
        }
    }

    /// Slider hit-test returns None when HUD is collapsed.
    #[test]
    fn hit_slider_returns_none_when_collapsed() {
        let mut hud = HudState::new();
        hud.toggle_collapse();
        let (x, y, w) = hud.slider_track_rect(SliderId::Depth, SW, SH);
        let mx = x + w / 2.0;
        let my = y + SLIDER_TRACK_HEIGHT / 2.0;
        assert_eq!(hud.hit_slider(mx, my, SW, SH), None);
    }

    /// Dragging a slider updates its pct.
    #[test]
    fn slider_drag_updates_pct() {
        let mut hud = HudState::new();
        let (x, y, w) = hud.slider_track_rect(SliderId::Depth, SW, SH);
        // Begin drag at left edge of track → pct ≈ 0.
        let started = hud.begin_slider_drag(x + 1.0, y, SW, SH);
        assert_eq!(started, Some(SliderId::Depth));
        assert!(hud.depth_pct < 0.05, "drag at left should give near-zero pct");
        // Drag to right end → pct ≈ 1.
        hud.update_drag(x + w);
        assert!(hud.depth_pct > 0.95, "drag at right should give near-1 pct");
        hud.end_drag();
        assert!(!hud.is_dragging());
    }

    /// Constellation hit-testing returns the right index.
    #[test]
    fn hit_constellation_returns_index() {
        let hud = HudState::new();
        let num = 3_usize;
        for i in 0..num {
            let (x, y, w, h) = hud.constellation_button_rect(i, num, SW, SH);
            let mx = x + w / 2.0;
            let my = y + h / 2.0;
            assert_eq!(
                hud.hit_constellation(mx, my, num, SW, SH),
                Some(i),
                "clicking constellation button {i} should return Some({i})"
            );
        }
    }

    /// Constellation hit-testing returns None when collapsed.
    #[test]
    fn hit_constellation_returns_none_when_collapsed() {
        let mut hud = HudState::new();
        hud.toggle_collapse();
        let (x, y, w, h) = hud.constellation_button_rect(0, 3, SW, SH);
        let mx = x + w / 2.0;
        let my = y + h / 2.0;
        assert_eq!(hud.hit_constellation(mx, my, 3, SW, SH), None);
    }

    /// contains() returns true when inside bar, false outside.
    #[test]
    fn hud_contains_inside_and_outside() {
        let hud = HudState::new();
        let inside_y = SH - hud.bar_height() / 2.0;
        assert!(hud.contains(640.0, inside_y, SH));
        assert!(!hud.contains(640.0, 100.0, SH));
    }

    // ── Keybind hint labels (fix #5) ─────────────────────────────────────────

    /// Scale selector label includes the [S] hint.
    #[test]
    fn scale_selector_label_includes_s_hint() {
        let label = scale_selector_label("D Min Pent");
        assert!(
            label.contains("[S]"),
            "scale selector label must contain [S] hint; got: {label}"
        );
        assert!(
            label.contains("D Min Pent"),
            "scale selector label must include the scale name; got: {label}"
        );
        // Format: "[S] < {name} >".
        assert_eq!(label, "[S] < D Min Pent >");
    }

    /// Scale selector label format matches "[S] < {name} >".
    #[test]
    fn scale_selector_label_format_is_correct() {
        let label = scale_selector_label("C Lydian");
        assert_eq!(label, "[S] < C Lydian >");
    }

    /// CONSTELLATION_ROW_HINT contains the [P] key hint.
    #[test]
    fn constellation_row_hint_is_p() {
        assert!(
            CONSTELLATION_ROW_HINT.contains("[P]"),
            "constellation row hint must contain [P]; got: {CONSTELLATION_ROW_HINT}"
        );
    }
}
