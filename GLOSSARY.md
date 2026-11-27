# Aetherion — Glossary

Canonical domain language. Terms here are binding for code, UI copy, and docs; when everyday usage conflicts with the glossary, the glossary wins.

## Canvas & physics

**Canvas** — The 2D liquid surface where nodes live and ripples propagate. Its boundary reflects ripples back into the field.

**Node** — An interactive entity placed on the canvas; the only spawnable object type. Selected via keys `1`–`3`.

**Pulse Emitter** — Node kind 1 (cyan). Emits a primary ripple at its beat interval. Pitchless.

**Resonator** — Node kind 2 (teal/violet). Silent until struck. On being struck: plays its assigned note and emits a secondary ripple. Inactive for ~350 ms after triggering (cooldown).

**Sub-Anchor** — Node kind 3 (deep indigo). Low-octave drone/swell triggered only by high-energy wave intersections.

**Ripple** — An expanding circular wavefront, tracked as `(origin, radius, max_radius, amplitude, hue)`. Decays naturally.

**Wavefront** — The leading edge of a ripple; the thing that strikes nodes.

**Wave Grid** — The 2D heightfield simulation grid underlying ripple propagation, fed to the GLSL water shader.

**Beat interval** — A Pulse Emitter's period between primary ripple emissions (1.5–4.0 s nominal).

**Pulse Tempo** — HUD slider; a global multiplier applied to every emitter's beat interval (Round 1, Q4).

## Music & audio

**Scale** — The active pitch set all node pitches quantize to: D Minor Pentatonic (default), C Lydian, F# Hirajoshi, A Dorian.

**Assigned note** — A resonator's pitch within the active scale; stepped with the scroll wheel.

**Voice** — One of 16 polyphonic synthesizer channels on the audio thread: dual detuned oscillators → ADSR → state-variable low-pass → stereo bus.

**Voice stealing** — When all 16 voices sound, the oldest sounding voice is reused (Round 1, Q3).

**AudioCommand** — Message the main thread pushes to the audio thread over the ring buffer: `TriggerNote`, `UpdateParams`.

**Depth** — HUD slider driving the state-variable low-pass cutoff ("underwater" filter).

**Space** — HUD slider driving the stereo ping-pong delay feedback ("space echo").

## Threading

**Main thread** — Runs the 60 FPS loop: window, input, physics, rendering.

**Audio thread** — The cpal real-time callback: pops AudioCommands, drives voices. Must never allocate, lock, or print.

**Ring buffer (rtrb)** — Lock-free SPSC channel between main and audio threads. One-way for commands; audio→main feedback goes via atomics.
