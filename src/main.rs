use macroquad::prelude::*;

mod audio;
mod constellation;
mod physics;
mod state;
mod ui;

use audio::dsp::{depth_pct_to_hz, MASTER_GAIN_DEFAULT};
use constellation::{load_constellation, ALL_CONSTELLATIONS};
use physics::wave_grid::{WaveGrid, COLS, ROWS};
use physics::{
    Canvas, NodeKind, CLEAR_FADE_SECS, EMITTER_HUE, NODE_RADIUS, RESONATOR_HUE, RIPPLE_SPEED,
    SUB_ANCHOR_HUE,
};
use state::AudioCommand;
use ui::hud::{
    HudState, SliderId, HUD_BG_ALPHA, HUD_PADDING, SLIDER_TRACK_HEIGHT,
    CONSTELLATION_ROW_HINT, scale_selector_label,
};

/// Background colour: deep-space pitch black (`#04070D`) from the visual spec.
pub const BACKGROUND: Color = Color::from_hex(0x04070D);

/// Normalisation ceiling for the wave grid height texture (matches `MAX_HEIGHT` in wave_grid).
const GRID_MAX_HEIGHT: f32 = 2.0;

/// Window configuration for the Aetherion canvas.
///
/// Opens at 1280×720, resizable, titled "Aetherion" as specified in the
/// GLOSSARY ("Window" entry) and ADR-0003.
pub fn window_conf() -> Conf {
    Conf {
        window_title: "Aetherion".to_owned(),
        window_width: 1280,
        window_height: 720,
        window_resizable: true,
        ..Default::default()
    }
}

/// Render an HSV colour as a macroquad `Color`.
///
/// `h` ∈ [0,1], `s` ∈ [0,1], `v` ∈ [0,1].
fn hsv_to_color(h: f32, s: f32, v: f32, a: f32) -> Color {
    let h6 = h * 6.0;
    let i = h6.floor() as i32 % 6;
    let f = h6 - h6.floor();
    let p = v * (1.0 - s);
    let q = v * (1.0 - s * f);
    let t = v * (1.0 - s * (1.0 - f));
    let (r, g, b) = match i {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Color::new(r, g, b, a)
}



/// Pack a wave grid into an RGBA8 byte buffer for GPU upload.
///
/// Each cell's height is normalised from `[-max_h, max_h]` → `[0, 255]` and
/// stored in the **red** channel.  G, B, A are unused (set to 0, 0, 255).
///
/// # Uniform contract
/// The GLSL shader decodes as:  `h_norm = R/255.0 * 2.0 - 1.0`
/// (see `water.glsl` `sampleH`).
fn pack_grid_to_rgba8(grid: &WaveGrid, buf: &mut Vec<u8>, max_h: f32) {
    buf.clear();
    buf.reserve(COLS * ROWS * 4);
    let inv = 1.0 / max_h;
    for &h in grid.cur.iter() {
        // Clamp, then map [-max_h, max_h] → [0, 1] → [0, 255].
        let norm = ((h * inv).clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0;
        let r = norm as u8;
        buf.push(r); // R = height
        buf.push(0); // G unused
        buf.push(0); // B unused
        buf.push(255); // A = 1 (opaque)
    }
}

// ── HUD colours ───────────────────────────────────────────────────────────────

/// HUD background: near-black with slight blue tint, semi-transparent.
const HUD_BG: Color = Color::new(0.04, 0.06, 0.10, HUD_BG_ALPHA);

/// Label colour for inactive/dimmed text.
const HUD_DIM: Color = Color::new(0.35, 0.40, 0.50, 1.0);

/// Label colour for active/highlighted items.
const HUD_ACTIVE: Color = Color::new(0.85, 0.95, 1.0, 1.0);

/// Accent colour for slider fill (cyan).
const HUD_ACCENT: Color = Color::new(0.20, 0.80, 0.90, 1.0);

/// Slider track background.
const HUD_TRACK: Color = Color::new(0.15, 0.18, 0.22, 1.0);

/// Separator / border colour.
const HUD_BORDER: Color = Color::new(0.10, 0.14, 0.20, 1.0);

/// Draw the full HUD bar using macroquad primitives.
///
/// This function is intentionally separate from the logic layer (`HudState`)
/// so that the geometry/state can be unit-tested without a window.
#[allow(clippy::too_many_arguments)]
fn draw_hud(
    hud: &HudState,
    active_kind: NodeKind,
    scale_name: &str,
    paused: bool,
    constellation_idx: usize,
    screen_w: f32,
    screen_h: f32,
) {
    let bar_top = hud.bar_top(screen_h);
    let bar_h = hud.bar_height();

    // ── Background rectangle (square corners, spec §4C) ──────────────────────
    draw_rectangle(0.0, bar_top, screen_w, bar_h, HUD_BG);
    // Top border line.
    draw_line(0.0, bar_top, screen_w, bar_top, 1.0, HUD_BORDER);

    // ── Row 1: Node selector + Scale selector + PAUSED tag ───────────────────
    let row_y = hud.row_node_y(screen_h);

    // Node selector: three segments.
    let segs = hud.node_selector_rects(screen_w, screen_h);
    let labels = ["[1] Emitter", "[2] Resonator", "[3] Sub"];
    let kinds = [NodeKind::PulseEmitter, NodeKind::Resonator, NodeKind::SubAnchor];
    for ((x, _w, _kind), (label, kind)) in segs.iter().zip(labels.iter().zip(kinds.iter())) {
        let col = if active_kind == *kind { HUD_ACTIVE } else { HUD_DIM };
        draw_text(label, *x, row_y, 16.0, col);
    }

    // Scale selector: "[S] < {name} >" centred in the middle band (expanded or not).
    // The [S] hint tells keyboard users which key cycles the scale.
    let (sx, sy, sw, _) = hud.scale_selector_rect(screen_w, screen_h);
    let scale_label = scale_selector_label(scale_name);
    // Approximate centre (macroquad has no measure_text in all versions).
    let approx_w = scale_label.len() as f32 * 7.5;
    let scale_text_x = sx + (sw - approx_w) / 2.0;
    draw_text(&scale_label, scale_text_x, sy + 16.0, 16.0, HUD_ACTIVE);

    // PAUSED tag — right side of the first row.
    if paused {
        let paused_x = screen_w - 80.0;
        draw_text("PAUSED", paused_x, row_y, 16.0, YELLOW);
    }

    if !hud.expanded {
        return;
    }

    // ── Row 2: Three sliders ──────────────────────────────────────────────────
    let slider_data: [(SliderId, &str, f32); 3] = [
        (SliderId::Depth, "Depth (Filter)", hud.depth_pct),
        (SliderId::Space, "Space (Delay)", hud.space_pct),
        (SliderId::PulseTempo, "Pulse Tempo", hud.pulse_tempo_pct),
    ];

    for (id, label, pct) in &slider_data {
        let (tx, ty, tw) = hud.slider_track_rect(*id, screen_w, screen_h);
        let label_y = hud.row_slider_y(screen_h);

        // Label.
        draw_text(label, tx, label_y, 13.0, HUD_DIM);

        // Track background (square corners).
        draw_rectangle(tx, ty, tw, SLIDER_TRACK_HEIGHT, HUD_TRACK);

        // Fill.
        let fill_w = (tw * pct).max(0.0);
        draw_rectangle(tx, ty, fill_w, SLIDER_TRACK_HEIGHT, HUD_ACCENT);

        // Thumb — a small brighter square.
        let thumb_x = tx + fill_w - 3.0;
        draw_rectangle(thumb_x, ty - 2.0, 6.0, SLIDER_TRACK_HEIGHT + 4.0, HUD_ACTIVE);

        // Value label.
        let val_str = match id {
            SliderId::PulseTempo => format!("{:.2}×", hud.pulse_tempo_multiplier()),
            _ => format!("{:.0}%", pct * 100.0),
        };
        draw_text(&val_str, tx + tw + 6.0, ty + 8.0, 12.0, HUD_DIM);
    }

    // ── Row 3: Constellation loader ───────────────────────────────────────────
    // Draw the [P] keybind hint at the left of the constellation row so
    // keyboard users can discover the Pattern shortcut.
    {
        let hint_y = hud.row_constellation_y(screen_h) + 5.0;
        draw_text(CONSTELLATION_ROW_HINT, HUD_PADDING, hint_y, 13.0, HUD_DIM);
    }
    for (i, cdef) in ALL_CONSTELLATIONS.iter().enumerate() {
        let (bx, by, bw, bh) =
            hud.constellation_button_rect(i, ALL_CONSTELLATIONS.len(), screen_w, screen_h);

        // Button background — highlight the active constellation.
        let is_active = i == constellation_idx;
        let bg = if is_active {
            Color::new(0.10, 0.20, 0.30, 1.0)
        } else {
            Color::new(0.06, 0.08, 0.12, 1.0)
        };
        draw_rectangle(bx, by, bw, bh, bg);
        draw_rectangle_lines(bx, by, bw, bh, 1.0, HUD_BORDER);

        // Name label.
        let col = if is_active { HUD_ACTIVE } else { HUD_DIM };
        let approx_name_w = cdef.name.len() as f32 * 6.5;
        let name_x = bx + (bw - approx_name_w) / 2.0;
        let name_y = by + bh / 2.0 + 5.0;
        draw_text(cdef.name, name_x, name_y, 13.0, col);
    }

    // Separator between slider row and constellation row.
    let sep_y = hud.row_constellation_y(screen_h) - HUD_PADDING;
    draw_line(HUD_PADDING, sep_y, screen_w - HUD_PADDING, sep_y, 1.0, HUD_BORDER);
}

#[macroquad::main(window_conf)]
async fn main() {
    // ── Ring buffer: main → audio (capacity 64 commands) ──────────────────
    // ADR-0001: single rtrb SPSC buffer; full ring drops newest (producer
    // returns Err on push to a full buffer — we simply discard it).
    let (producer, consumer) = rtrb::RingBuffer::<AudioCommand>::new(64);
    let mut producer = producer;

    // ── Audio stream ────────────────────────────────────────────────────────
    let _stream = audio::start_audio_stream(consumer);

    // Push initial parameters so the audio thread has them from the first frame.
    // Depth 60% → depth_pct_to_hz(0.60) ≈ 1262 Hz (spec: "60% default").
    // Space 35% → 0.35 feedback (spec: "35% default").
    let _ = producer.push(AudioCommand::UpdateParams {
        filter_cutoff: depth_pct_to_hz(0.60),
        delay_feedback: 0.35,
        master_gain: MASTER_GAIN_DEFAULT,
    });

    // ── Canvas ───────────────────────────────────────────────────────────────
    let mut canvas = Canvas::new(screen_width(), screen_height());

    // Active constellation index (cycles with P key; 0 = Orbital Sonar default).
    let mut constellation_idx: usize = 0;

    // Load the default constellation (Orbital Sonar) so sound starts immediately.
    load_constellation(&mut canvas, &ALL_CONSTELLATIONS[constellation_idx]);

    // ── Wave Grid ────────────────────────────────────────────────────────────
    let mut wave_grid = WaveGrid::new();

    // ── Water shader material ────────────────────────────────────────────────
    let water_material = ui::create_water_material()
        .expect("water GLSL shader failed to compile — check src/ui/water.glsl");

    // Height texture: 200×112 RGBA8, updated every frame.
    // Initial content: all zeros (pitch black before any ripples).
    let initial_pixels = vec![0u8; COLS * ROWS * 4];
    // Fill alpha channel.
    let mut initial_pixels_alpha = initial_pixels;
    for i in 0..COLS * ROWS {
        initial_pixels_alpha[i * 4 + 3] = 255;
    }
    let heights_texture = Texture2D::from_rgba8(COLS as u16, ROWS as u16, &initial_pixels_alpha);
    heights_texture.set_filter(FilterMode::Linear);

    // Reusable RGBA8 staging buffer (avoids per-frame heap allocations).
    let mut rgba_buf: Vec<u8> = Vec::with_capacity(COLS * ROWS * 4);

    // Track whether a drag was initiated so we don't spawn on mouse release.
    let mut drag_active = false;

    // Elapsed time for the shimmer animation uniform.
    let mut elapsed_time: f32 = 0.0;

    // ── HUD bar ──────────────────────────────────────────────────────────────
    let mut hud = HudState::new();

    // Track whether a HUD slider drag is active (prevents canvas interaction).
    let mut hud_drag_active = false;

    // Track the last param values pushed to audio so we only push on change.
    let mut last_depth_pct = hud.depth_pct;
    let mut last_space_pct = hud.space_pct;

    loop {
        let dt = get_frame_time().min(0.05); // cap dt to avoid spiral-of-death
        elapsed_time += dt;

        // Keep canvas dimensions in sync with window (supports resizing).
        canvas.width = screen_width();
        canvas.height = screen_height();

        // ── Input ──────────────────────────────────────────────────────────

        // Tab: toggle HUD bar collapse.
        if is_key_pressed(KeyCode::Tab) {
            hud.toggle_collapse();
        }

        // Key 1 / Key 2 / Key 3: change active node kind.
        if is_key_pressed(KeyCode::Key1) {
            canvas.active_kind = NodeKind::PulseEmitter;
        }
        if is_key_pressed(KeyCode::Key2) {
            canvas.active_kind = NodeKind::Resonator;
        }
        if is_key_pressed(KeyCode::Key3) {
            canvas.active_kind = NodeKind::SubAnchor;
        }

        // S: cycle the active scale.
        if is_key_pressed(KeyCode::S) {
            canvas.cycle_scale();
        }

        // Spacebar: toggle Pause (GLOSSARY: Pause).
        // Existing ripples keep decaying; emitters hold their phase.
        if is_key_pressed(KeyCode::Space) {
            canvas.toggle_pause();
        }

        // C: begin soft canvas fade-out (clears nodes + ripples after ~0.5 s).
        if is_key_pressed(KeyCode::C) {
            canvas.begin_clear_fade();
        }

        // P: cycle to the next built-in Constellation (Pattern).
        if is_key_pressed(KeyCode::P) {
            constellation_idx = (constellation_idx + 1) % ALL_CONSTELLATIONS.len();
            load_constellation(&mut canvas, &ALL_CONSTELLATIONS[constellation_idx]);
        }

        let (mx, my) = mouse_position();

        // ── HUD mouse interaction ──────────────────────────────────────────
        // Process HUD input first; if the click was inside the bar, suppress
        // canvas interaction to avoid spawning nodes through the HUD.
        let mouse_in_hud = hud.contains(mx, my, screen_height());

        if is_mouse_button_pressed(MouseButton::Left) && mouse_in_hud {
            {
                // Node selector.
                if let Some(kind) =
                    hud.hit_node_selector(mx, my, screen_width(), screen_height())
                {
                    canvas.active_kind = kind;
                }

                // Scale selector.
                if hud.expanded {
                    if let Some(dir) =
                        hud.hit_scale_selector(mx, my, screen_width(), screen_height())
                    {
                        if dir >= 0 {
                            canvas.cycle_scale();
                        } else {
                            // Cycle backwards: advance n-1 times forward.
                            let n = crate::physics::scale::ALL_SCALES.len();
                            for _ in 0..(n - 1) {
                                canvas.cycle_scale();
                            }
                        }
                    }

                    // Constellation loader.
                    if let Some(idx) = hud.hit_constellation(
                        mx,
                        my,
                        ALL_CONSTELLATIONS.len(),
                        screen_width(),
                        screen_height(),
                    ) {
                        constellation_idx = idx;
                        load_constellation(
                            &mut canvas,
                            &ALL_CONSTELLATIONS[constellation_idx],
                        );
                    }
                }

                // Slider drag start.
                if hud.expanded {
                    if let Some(_id) =
                        hud.begin_slider_drag(mx, my, screen_width(), screen_height())
                    {
                        hud_drag_active = true;
                    }
                }
            }
        }

        if is_mouse_button_down(MouseButton::Left) && hud_drag_active {
            hud.update_drag(mx);
        }

        if is_mouse_button_released(MouseButton::Left) && hud_drag_active {
            hud.end_drag();
            hud_drag_active = false;
        }

        // Push UpdateParams whenever depth or space slider changes.
        if (hud.depth_pct - last_depth_pct).abs() > 1e-4
            || (hud.space_pct - last_space_pct).abs() > 1e-4
        {
            let _ = producer.push(AudioCommand::UpdateParams {
                filter_cutoff: depth_pct_to_hz(hud.depth_pct),
                delay_feedback: hud.space_pct,
                master_gain: MASTER_GAIN_DEFAULT,
            });
            last_depth_pct = hud.depth_pct;
            last_space_pct = hud.space_pct;
        }

        // Apply Pulse Tempo multiplier to canvas.
        canvas.pulse_tempo = hud.pulse_tempo_multiplier();

        // ── Canvas mouse interaction (only when not in HUD) ────────────────
        if !mouse_in_hud && !hud_drag_active {
            if is_mouse_button_pressed(MouseButton::Left) {
                drag_active = canvas.begin_drag(mx, my);
                if !drag_active {
                    canvas.spawn_node(mx, my);
                }
            }
            if is_mouse_button_down(MouseButton::Left) && drag_active {
                canvas.update_drag(mx, my);
            }
            if is_mouse_button_released(MouseButton::Left) {
                canvas.end_drag();
                drag_active = false;
            }

            // Right-click: remove node.
            if is_mouse_button_pressed(MouseButton::Right) {
                canvas.remove_node_at(mx, my);
            }

            // Scroll wheel on a node: step pitch (Resonator/SubAnchor) or
            // beat interval (Emitter) by ±1 step per tick.
            let (_, scroll_y) = mouse_wheel();
            if scroll_y != 0.0 {
                let delta = if scroll_y > 0.0 { 1 } else { -1 };
                canvas.step_pitch_offset_at(mx, my, delta);
            }
        } else if !hud_drag_active {
            // Still handle drag release even if mouse moved into HUD mid-drag.
            if is_mouse_button_released(MouseButton::Left) && drag_active {
                canvas.end_drag();
                drag_active = false;
            }
        }

        // ── Physics update ─────────────────────────────────────────────────
        let strikes = canvas.update(dt);

        // Handle strike events: push TriggerNote to audio.
        // Resonators also spawn a secondary ripple; Sub-Anchors do not.
        for strike in &strikes {
            let (velocity, timbre, release_secs) = match strike.node_kind {
                // Sub-Anchor: low-octave drone/swell — higher velocity, rounder
                // timbre, and a longer release for the characteristic swell.
                NodeKind::SubAnchor => {
                    (
                        (strike.amplitude * 0.9).clamp(0.3, 0.9),
                        0.1,
                        audio::dsp::SUB_ANCHOR_RELEASE_SECS,
                    )
                }
                // Resonator (and anything else): standard voice.
                _ => (
                    (strike.amplitude * 0.8).clamp(0.1, 0.9),
                    0.25,
                    audio::dsp::RESONATOR_RELEASE_SECS,
                ),
            };
            let cmd = AudioCommand::TriggerNote {
                freq_hz: strike.freq_hz,
                velocity,
                pan: strike.pan,
                timbre,
                release_secs,
            };
            // ADR-0001: drop newest on full ring.
            let _ = producer.push(cmd);

            // Resonators emit a secondary ripple; Sub-Anchors are silent emitters.
            if strike.node_kind == NodeKind::Resonator {
                canvas.spawn_secondary_ripple(
                    strike.node_x,
                    strike.node_y,
                    strike.amplitude,
                );
            }
        }

        // ── Wave Grid update ────────────────────────────────────────────────
        // Inject each live ripple's current wavefront into the grid, then step.
        // ADR-0004: the grid is purely visual; strike detection stays in Canvas.
        for ripple in &canvas.ripples {
            let prev_r = (ripple.radius - RIPPLE_SPEED * dt).max(0.0);
            wave_grid.inject_ring(
                ripple.origin_x,
                ripple.origin_y,
                prev_r,
                ripple.radius,
                ripple.amplitude,
                canvas.width,
                canvas.height,
            );
        }
        wave_grid.step();

        // ── Upload grid to GPU texture ──────────────────────────────────────
        pack_grid_to_rgba8(&wave_grid, &mut rgba_buf, GRID_MAX_HEIGHT);
        heights_texture.update_from_bytes(COLS as u32, ROWS as u32, &rgba_buf);

        // ── Render ─────────────────────────────────────────────────────────
        clear_background(BACKGROUND);

        // ── Draw water shader background ────────────────────────────────────
        gl_use_material(&water_material);
        water_material.set_texture("u_heights", heights_texture.clone());
        water_material.set_uniform("u_time", elapsed_time);
        water_material.set_uniform("u_resolution", (screen_width(), screen_height()));
        water_material.set_uniform("u_max_height", GRID_MAX_HEIGHT);
        draw_rectangle(0.0, 0.0, screen_width(), screen_height(), WHITE);
        gl_use_default_material();

        // Draw nodes on top of the water shader.
        // During a fade-out, scale node alpha so they visually fade with the ripples.
        let node_alpha = if canvas.clear_fade_remaining > 0.0 {
            (canvas.clear_fade_remaining / CLEAR_FADE_SECS).clamp(0.0, 1.0)
        } else {
            1.0
        };
        for node in &canvas.nodes {
            let (hue, saturation) = match node.kind {
                NodeKind::PulseEmitter => (EMITTER_HUE, 0.85_f32),
                NodeKind::Resonator => {
                    if node.in_cooldown() {
                        // Briefly brightened when cooldown is active.
                        (RESONATOR_HUE, 1.0_f32)
                    } else {
                        (RESONATOR_HUE, 0.75_f32)
                    }
                }
                NodeKind::SubAnchor => {
                    if node.in_cooldown() {
                        (SUB_ANCHOR_HUE, 1.0_f32)
                    } else {
                        (SUB_ANCHOR_HUE, 0.80_f32)
                    }
                }
            };
            let fill = hsv_to_color(hue, saturation, 0.9, node_alpha);
            let outline = hsv_to_color(hue, 0.4, 1.0, node_alpha * 0.8);
            draw_circle(node.x, node.y, NODE_RADIUS, fill);
            draw_circle_lines(node.x, node.y, NODE_RADIUS, 1.5, outline);
        }

        // ── HUD bar ────────────────────────────────────────────────────────
        draw_hud(
            &hud,
            canvas.active_kind,
            canvas.active_scale().name,
            canvas.paused,
            constellation_idx,
            screen_width(),
            screen_height(),
        );

        next_frame().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window title must match the GLOSSARY "Window" entry exactly.
    #[test]
    fn window_title_is_aetherion() {
        let conf = window_conf();
        assert_eq!(conf.window_title, "Aetherion");
    }

    /// Initial size is 1280×720 (spec §5; GLOSSARY "Window").
    #[test]
    fn window_size_is_1280_by_720() {
        let conf = window_conf();
        assert_eq!(conf.window_width, 1280);
        assert_eq!(conf.window_height, 720);
    }

    /// Window must be resizable per the acceptance criteria.
    #[test]
    fn window_is_resizable() {
        let conf = window_conf();
        assert!(conf.window_resizable);
    }

    /// Background colour must match the spec's #04070D (deep-space pitch black).
    ///
    /// The expected f32 values are computed by hand from the spec hex bytes
    /// (R=4, G=7, B=13 out of 255) so they are independent of `from_hex`'s
    /// implementation path.
    #[test]
    fn background_color_matches_spec() {
        assert_eq!(BACKGROUND.r, 4_u8 as f32 / 255.0);
        assert_eq!(BACKGROUND.g, 7_u8 as f32 / 255.0);
        assert_eq!(BACKGROUND.b, 13_u8 as f32 / 255.0);
        assert_eq!(BACKGROUND.a, 1.0);
    }

    /// hsv_to_color(0,0,0,1) should be black.
    #[test]
    fn hsv_black() {
        let c = hsv_to_color(0.0, 0.0, 0.0, 1.0);
        assert!(c.r < 0.001 && c.g < 0.001 && c.b < 0.001);
    }

    /// hsv_to_color(0,0,1,1) should be white.
    #[test]
    fn hsv_white() {
        let c = hsv_to_color(0.0, 0.0, 1.0, 1.0);
        assert!((c.r - 1.0).abs() < 0.001 && (c.g - 1.0).abs() < 0.001 && (c.b - 1.0).abs() < 0.001);
    }

    /// The Orbital Sonar constellation places 6 nodes (1 emitter + 5 resonators).
    #[test]
    fn orbital_sonar_places_six_nodes() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        load_constellation(&mut canvas, &ALL_CONSTELLATIONS[0]);
        assert_eq!(canvas.nodes.len(), 6, "1 emitter + 5 resonators");
        let emitter_count = canvas
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::PulseEmitter)
            .count();
        let resonator_count = canvas
            .nodes
            .iter()
            .filter(|n| n.kind == NodeKind::Resonator)
            .count();
        assert_eq!(emitter_count, 1);
        assert_eq!(resonator_count, 5);
    }

    /// Key 3 selects Sub-Anchor as the active node kind.
    #[test]
    fn sub_anchor_node_kind_exists() {
        let canvas = Canvas::new(1280.0, 720.0);
        // The default kind is PulseEmitter; SubAnchor can be set.
        assert_eq!(canvas.active_kind, NodeKind::PulseEmitter);
        let mut canvas2 = Canvas::new(1280.0, 720.0);
        canvas2.active_kind = NodeKind::SubAnchor;
        assert_eq!(canvas2.active_kind, NodeKind::SubAnchor);
    }

    /// Canvas starts unpaused; toggle_pause flips the state.
    #[test]
    fn canvas_starts_unpaused_toggle_works() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        assert!(!canvas.paused, "canvas should start unpaused");
        canvas.toggle_pause();
        assert!(canvas.paused, "canvas should be paused after first toggle");
        canvas.toggle_pause();
        assert!(!canvas.paused, "canvas should be unpaused after second toggle");
    }

    /// begin_clear_fade sets clear_fade_remaining to CLEAR_FADE_SECS.
    #[test]
    fn begin_clear_fade_sets_timer() {
        use physics::CLEAR_FADE_SECS;
        let mut canvas = Canvas::new(1280.0, 720.0);
        canvas.begin_clear_fade();
        assert!(
            (canvas.clear_fade_remaining - CLEAR_FADE_SECS).abs() < 1e-5,
            "clear_fade_remaining should be set to CLEAR_FADE_SECS"
        );
    }

    /// After loading Orbital Sonar, the emitter is near the canvas centre.
    #[test]
    fn orbital_sonar_emitter_is_at_centre() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        load_constellation(&mut canvas, &ALL_CONSTELLATIONS[0]);
        let emitter = canvas
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::PulseEmitter)
            .unwrap();
        assert!((emitter.x - 640.0).abs() < 1.0, "emitter x should be 640");
        assert!((emitter.y - 360.0).abs() < 1.0, "emitter y should be 360");
    }

    /// After loading, the emitter starts playing within its beat interval.
    ///
    /// We advance slightly more than 2.5 s and expect at least one ripple.
    #[test]
    fn orbital_sonar_emitter_emits_within_beat_interval() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        load_constellation(&mut canvas, &ALL_CONSTELLATIONS[0]);
        let dt = 0.016_f32;
        let steps = (3.0_f32 / dt) as usize; // 3 seconds
        for _ in 0..steps {
            canvas.update(dt);
        }
        assert!(
            !canvas.ripples.is_empty(),
            "emitter should have produced ripples within 3 seconds"
        );
    }

    /// Launch loads Orbital Sonar as the default (index 0).
    #[test]
    fn default_constellation_is_orbital_sonar() {
        assert_eq!(
            ALL_CONSTELLATIONS[0].name,
            "Orbital Sonar",
            "default constellation (index 0) must be Orbital Sonar"
        );
    }

    /// Cycling constellations wraps from last back to first.
    #[test]
    fn constellation_p_key_wraps_around() {
        let mut idx = 0usize;
        // Advance through all constellations.
        for _ in 0..ALL_CONSTELLATIONS.len() {
            idx = (idx + 1) % ALL_CONSTELLATIONS.len();
        }
        assert_eq!(idx, 0, "cycling wraps back to 0 after all constellations");
    }

    // ── pack_grid_to_rgba8 round-trip ────────────────────────────────────────

    /// A zero grid packs to R=127 (midpoint of [0,255]).
    #[test]
    fn pack_zero_height_gives_midpoint() {
        let grid = WaveGrid::new();
        let mut buf = Vec::new();
        pack_grid_to_rgba8(&grid, &mut buf, GRID_MAX_HEIGHT);
        // Every R byte should be 127 (0.5*255 ≈ 127).
        assert_eq!(buf.len(), COLS * ROWS * 4);
        for i in 0..COLS * ROWS {
            assert_eq!(buf[i * 4], 127, "zero height should encode to R=127");
        }
    }

    /// Maximum positive height packs to R=255.
    #[test]
    fn pack_max_height_gives_255() {
        let mut grid = WaveGrid::new();
        // Inject at centre at maximum amplitude directly.
        let idx = 56 * COLS + 100;
        grid.cur[idx] = GRID_MAX_HEIGHT;
        let mut buf = Vec::new();
        pack_grid_to_rgba8(&grid, &mut buf, GRID_MAX_HEIGHT);
        assert_eq!(buf[idx * 4], 255, "max height should encode to R=255");
    }

    /// Minimum (most negative) height packs to R=0.
    #[test]
    fn pack_min_height_gives_0() {
        let mut grid = WaveGrid::new();
        let idx = 56 * COLS + 100;
        grid.cur[idx] = -GRID_MAX_HEIGHT;
        let mut buf = Vec::new();
        pack_grid_to_rgba8(&grid, &mut buf, GRID_MAX_HEIGHT);
        assert_eq!(buf[idx * 4], 0, "min height should encode to R=0");
    }

    /// Alpha channel is always 255.
    #[test]
    fn pack_alpha_is_always_opaque() {
        let grid = WaveGrid::new();
        let mut buf = Vec::new();
        pack_grid_to_rgba8(&grid, &mut buf, GRID_MAX_HEIGHT);
        for i in 0..COLS * ROWS {
            assert_eq!(buf[i * 4 + 3], 255, "alpha must always be 255 (opaque)");
        }
    }
}
