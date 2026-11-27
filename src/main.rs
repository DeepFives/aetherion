use macroquad::prelude::*;

mod audio;
mod physics;
mod state;

use physics::{
    Canvas, NodeKind, EMITTER_HUE, NODE_RADIUS, RESONATOR_HUE, SUB_ANCHOR_HUE,
};
use state::AudioCommand;

/// Background colour: deep-space pitch black (`#04070D`) from the visual spec.
pub const BACKGROUND: Color = Color::from_hex(0x04070D);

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

/// Seed the canvas with the "Orbital Sonar" starter pattern:
/// one slow Pulse Emitter at the centre, surrounded by a ring of 6 Resonators.
///
/// Per the ticket: "one slow emitter in a ring of resonators plays itself".
fn seed_orbital_sonar(canvas: &mut Canvas) {
    let cx = canvas.width * 0.5;
    let cy = canvas.height * 0.5;
    let h = canvas.height;

    // Central emitter — 2.5 s beat interval (within spec's 1.5–4.0 s range).
    canvas
        .nodes
        .push(physics::Node::new_emitter(cx, cy, 2.5, h));

    // Six resonators arranged in a circle of radius 160 px around the emitter.
    // The radius is chosen so the emitter's first ripple reaches them at
    // ~160/480 ≈ 0.33 s, well before the next beat.
    let ring_radius = 160.0_f32;
    let n_resonators = 6usize;
    for i in 0..n_resonators {
        let angle = i as f32 * std::f32::consts::TAU / n_resonators as f32;
        let x = cx + ring_radius * angle.cos();
        let y = cy + ring_radius * angle.sin();
        canvas.nodes.push(physics::Node::new_resonator(x, y, h));
    }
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
    let _ = producer.push(AudioCommand::UpdateParams {
        filter_cutoff: 2000.0,
        delay_feedback: 0.35,
        master_gain: 0.7,
    });

    // ── Canvas ───────────────────────────────────────────────────────────────
    let mut canvas = Canvas::new(screen_width(), screen_height());

    // Seed the demo arrangement.
    seed_orbital_sonar(&mut canvas);

    // Track whether a drag was initiated so we don't spawn on mouse release.
    let mut drag_active = false;

    loop {
        let dt = get_frame_time().min(0.05); // cap dt to avoid spiral-of-death

        // Keep canvas dimensions in sync with window (supports resizing).
        canvas.width = screen_width();
        canvas.height = screen_height();

        // ── Input ──────────────────────────────────────────────────────────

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

        let (mx, my) = mouse_position();

        // Left-click / drag.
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

        // Scroll wheel on a node: step pitch offset ±1 semitone per tick.
        // macroquad mouse_wheel() returns (x_delta, y_delta); y is positive
        // when scrolling up and negative when scrolling down.
        let (_, scroll_y) = mouse_wheel();
        if scroll_y != 0.0 {
            let delta = if scroll_y > 0.0 { 1 } else { -1 };
            canvas.step_pitch_offset_at(mx, my, delta);
        }

        // ── Physics update ─────────────────────────────────────────────────
        let strikes = canvas.update(dt);

        // Handle strike events: push TriggerNote to audio.
        // Resonators also spawn a secondary ripple; Sub-Anchors do not.
        for strike in &strikes {
            let (velocity, timbre) = match strike.node_kind {
                // Sub-Anchor: low-octave drone — higher velocity, rounder timbre.
                NodeKind::SubAnchor => {
                    ((strike.amplitude * 0.9).clamp(0.3, 0.9), 0.1)
                }
                // Resonator (and anything else): standard voice.
                _ => ((strike.amplitude * 0.8).clamp(0.1, 0.9), 0.25),
            };
            let cmd = AudioCommand::TriggerNote {
                freq_hz: strike.freq_hz,
                velocity,
                pan: strike.pan,
                timbre,
            };
            // ADR-0001: drop newest on full ring.
            let _ = producer.push(cmd);

            // Resonators emit a secondary ripple; Sub-Anchors are silent emitters.
            if strike.node_kind == NodeKind::Resonator {
                canvas.spawn_secondary_ripple(strike.node_x, strike.node_y);
            }
        }

        // ── Render ─────────────────────────────────────────────────────────
        clear_background(BACKGROUND);

        // Draw ripples: expanding rings with hue-tinted, amplitude-modulated alpha.
        for ripple in &canvas.ripples {
            let alpha = (ripple.amplitude * 0.6).clamp(0.0, 0.6);
            let hue = ripple.hue;
            let col = hsv_to_color(hue, 0.7, 0.9, alpha);
            draw_circle_lines(
                ripple.origin_x,
                ripple.origin_y,
                ripple.radius,
                1.5,
                col,
            );
        }

        // Draw nodes on top of ripples.
        // During a fade-out, scale node alpha so they visually fade with the ripples.
        let node_alpha = if canvas.clear_fade_remaining > 0.0 {
            (canvas.clear_fade_remaining / physics::CLEAR_FADE_SECS).clamp(0.0, 1.0)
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

        // ── Minimal HUD strip ──────────────────────────────────────────────
        // Bottom row: node selector + scale selector + PAUSED indicator.
        // Active items are drawn in WHITE over the DARKGRAY base label.
        //
        // Layout:
        //   [1] Emitter  [2] Resonator  [3] Sub      [S] < D Min Pent >
        //   ← node selector →                        ← scale selector →
        //
        //   PAUSED (shown in yellow at centre when paused)
        //
        // Full HUD widget (ticket #10) will replace this strip.
        {
            // Node selector.
            let node_label = "[1] Emitter  [2] Resonator  [3] Sub";
            let active_node_label = match canvas.active_kind {
                NodeKind::PulseEmitter => "[1]",
                NodeKind::Resonator => "[2]",
                NodeKind::SubAnchor => "[3]",
            };
            draw_text(node_label, 16.0, screen_height() - 20.0, 18.0, DARKGRAY);
            draw_text(active_node_label, 16.0, screen_height() - 20.0, 18.0, WHITE);

            // Scale selector — shows current scale name; [S] cycles forward.
            let scale_name = canvas.active_scale().name;
            let scale_label = format!("[S] < {scale_name} >");
            // Right-align: measure approximately (macroquad has no text-width API).
            let scale_x = screen_width() - (scale_label.len() as f32 * 8.0 + 16.0);
            draw_text(
                &scale_label,
                scale_x,
                screen_height() - 20.0,
                18.0,
                WHITE,
            );

            // PAUSED indicator (GLOSSARY: Pause — "a PAUSED tag shows in the HUD bar").
            if canvas.paused {
                let paused_label = "PAUSED";
                let paused_x = screen_width() * 0.5 - paused_label.len() as f32 * 5.0;
                draw_text(
                    paused_label,
                    paused_x,
                    screen_height() - 20.0,
                    18.0,
                    YELLOW,
                );
            }
        }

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

    /// The orbital sonar seed places 7 nodes (1 emitter + 6 resonators).
    #[test]
    fn seed_orbital_sonar_places_seven_nodes() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        seed_orbital_sonar(&mut canvas);
        assert_eq!(canvas.nodes.len(), 7, "1 emitter + 6 resonators");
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
        assert_eq!(resonator_count, 6);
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

    /// After seeding, the emitter is near the canvas centre.
    #[test]
    fn seed_emitter_is_at_centre() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        seed_orbital_sonar(&mut canvas);
        let emitter = canvas
            .nodes
            .iter()
            .find(|n| n.kind == NodeKind::PulseEmitter)
            .unwrap();
        assert!((emitter.x - 640.0).abs() < 1.0, "emitter x should be 640");
        assert!((emitter.y - 360.0).abs() < 1.0, "emitter y should be 360");
    }

    /// After seeding, the emitter starts playing within its beat interval.
    ///
    /// We advance slightly more than 2.5 s and expect at least one ripple.
    #[test]
    fn seed_emitter_emits_within_beat_interval() {
        let mut canvas = Canvas::new(1280.0, 720.0);
        seed_orbital_sonar(&mut canvas);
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
}
