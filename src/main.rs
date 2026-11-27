use macroquad::prelude::*;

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
    loop {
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
