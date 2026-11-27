use macroquad::prelude::*;

mod audio;
mod state;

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

#[macroquad::main(window_conf)]
async fn main() {
    // ── Ring buffer: main → audio (capacity 64 commands) ──────────────────
    // ADR-0001: single rtrb SPSC buffer; full ring drops newest (producer
    // returns Err on push to a full buffer — we simply discard it).
    let (producer, consumer) = rtrb::RingBuffer::<AudioCommand>::new(64);

    // Wrap in a Cell so the closure below can mutate it without a Mutex.
    // Producer is used only on the main thread; no cross-thread sharing.
    let mut producer = producer;

    // ── Audio stream ────────────────────────────────────────────────────────
    // Keep the stream alive for the duration of the program.
    // Returns None on headless systems; audio is then silently absent.
    let _stream = audio::start_audio_stream(consumer);

    // Push initial parameters so the audio thread has them from the first frame.
    // These match the HUD defaults from the GLOSSARY (Depth 60% ≈ 2000 Hz,
    // Space 35% feedback, master gain 1.0).
    let _ = producer.push(AudioCommand::UpdateParams {
        filter_cutoff: 2000.0,
        delay_feedback: 0.35,
        master_gain: 1.0,
    });

    // ── A major chord: A4, C#5, E5 ─────────────────────────────────────────
    // Frequencies and pan positions (left → centre → right) so panning is
    // audible: root left, third centre, fifth right.
    const CHORD: &[(f32, f32)] = &[
        (440.0, -0.6),   // A4  — left
        (554.37, 0.0),   // C#5 — centre
        (659.25, 0.6),   // E5  — right
    ];

    loop {
        // ── Input ──────────────────────────────────────────────────────────
        if is_key_pressed(KeyCode::Space) {
            for &(freq_hz, pan) in CHORD {
                let cmd = AudioCommand::TriggerNote {
                    freq_hz,
                    velocity: 0.6,
                    pan,
                    timbre: 0.3, // slight triangle blend for warmth
                };
                // ADR-0001: drop newest on full ring (ignore Err).
                let _ = producer.push(cmd);
            }
        }

        // ── Render ─────────────────────────────────────────────────────────
        clear_background(BACKGROUND);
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
        // These literals are the canonical source of truth for this test,
        // derived by hand from spec §1 ("#04070D").
        assert_eq!(BACKGROUND.r, 4_u8 as f32 / 255.0);
        assert_eq!(BACKGROUND.g, 7_u8 as f32 / 255.0);
        assert_eq!(BACKGROUND.b, 13_u8 as f32 / 255.0);
        assert_eq!(BACKGROUND.a, 1.0);
    }
}
