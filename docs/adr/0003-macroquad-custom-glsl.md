# ADR 0003: macroquad with custom GLSL for graphics

Date: 2026-11-27
Status: Accepted

## Context

The visual layer needs windowing, input, 2D rendering, and a custom fragment shader for the water surface and bioluminescent glow. Larger engines (e.g. bevy) would inflate the dependency tree far beyond the spec's intent.

## Decision

Use macroquad for window, input, and 2D rendering, with a hand-written GLSL fragment shader (`src/ui/water.glsl`) driven by uniforms from the wave grid.

## Consequences

- Lightweight binary and a single-threaded main loop, fitting the 60 FPS design.
- We own the shader and its uniform contract with the wave grid.
- Locked to macroquad's API surface and its GL backend (miniquad).
