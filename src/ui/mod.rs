//! UI module — GLSL water shader material and HUD bar.
//!
//! The water material wraps macroquad's `load_material` API (ADR-0003) and
//! owns the uniform contract with the wave grid.
//!
//! # Uniform contract (wave grid → GLSL)
//!
//! | Name           | Binding                  | Description                                  |
//! |----------------|--------------------------|----------------------------------------------|
//! | `u_heights`    | texture, slot 0          | 200×112 RGBA8; R-channel = normalised height |
//! | `u_time`       | uniform float            | Elapsed seconds (drives shimmer animation)   |
//! | `u_resolution` | uniform vec2             | Canvas width/height in pixels                |
//! | `u_max_height` | uniform float            | Normalisation ceiling; default 2.0           |
//!
//! Height encoding:  `h ∈ [-max_height, max_height]` → `R_byte = (h/max_height + 1) / 2 * 255`.
//! The shader decodes as `h_norm = R * 2 - 1` where `R` ∈ [0, 1].

pub mod hud;

use macroquad::prelude::*;

/// Shader GLSL source (compiled at runtime by the GL driver).
const WATER_FRAG: &str = include_str!("water.glsl");

/// Pass-through vertex shader — identical to macroquad's default.
const WATER_VERT: &str = r#"#version 100
attribute vec3 position;
attribute vec2 texcoord;
attribute vec4 color0;

varying lowp vec2 v_uv;
varying lowp vec4 v_color;

uniform mat4 Model;
uniform mat4 Projection;

void main() {
    gl_Position = Projection * Model * vec4(position, 1.0);
    v_uv    = texcoord;
    v_color = color0;
}
"#;

/// Create the macroquad water material.
///
/// Returns `Err` if GLSL compilation fails (surfaces only at runtime;
/// no headless shader path exists).
pub fn create_water_material() -> Result<Material, macroquad::Error> {
    load_material(
        ShaderSource::Glsl {
            vertex: WATER_VERT,
            fragment: WATER_FRAG,
        },
        MaterialParams {
            textures: vec!["u_heights".to_string()],
            uniforms: vec![
                UniformDesc::new("u_time", UniformType::Float1),
                UniformDesc::new("u_resolution", UniformType::Float2),
                UniformDesc::new("u_max_height", UniformType::Float1),
            ],
            ..Default::default()
        },
    )
}
