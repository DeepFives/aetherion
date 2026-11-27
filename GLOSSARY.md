# Aetherion — Glossary

Canonical domain language. Terms here are binding for code, UI copy, and docs; when everyday usage conflicts with the glossary, the glossary wins.

## Canvas & physics

**Canvas** — The 2D liquid surface where nodes live and ripples propagate. Its boundary reflects ripples back into the field.

**Node** — An interactive entity placed on the canvas; the only spawnable object type. Selected via keys `1`–`3`.

**Pulse Emitter** — Node kind 1 (cyan). Emits a primary ripple at its beat interval. Pitchless.

**Resonator** — Node kind 2 (teal/violet). Silent until struck by a wavefront at or above the strike threshold. On being struck: plays its assigned note and emits a secondary ripple at a fraction of the striking amplitude. Inactive for ~350 ms after triggering (cooldown).

**Sub-Anchor** — Node kind 3 (deep indigo). Low-octave drone/swell triggered only by wave intersections whose amplitude at the node reaches the strike threshold (shared with Resonators; ADR 0006).

**Ripple** — An expanding circular wavefront, tracked as `(origin, radius, max_radius, amplitude, hue)`. Decays naturally.

**Wavefront** — The leading edge of a ripple; the thing that strikes nodes.

**Wave Grid** — The 2D heightfield simulation grid underlying ripple propagation (200×112 cells, Round 2, Q4), fed to the GLSL water shader.

**Strike** — A wavefront crossing a node's position with amplitude at or above the strike threshold (ADR 0006). A node reacts at most once per ring pass; a boundary-reflected ring may strike again on its return pass (Round 2, Q1; ADR 0004).

**Beat interval** — A Pulse Emitter's period between primary ripple emissions (1.5–4.0 s nominal).

**Pulse Tempo** — HUD slider; a global multiplier applied to every emitter's beat interval (Round 1, Q4).

**Constellation** — A built-in starter arrangement of nodes: *Orbital Sonar* (one slow emitter in a ring of resonators), *Tidal Polyrhythm* (three emitters at coprime intervals interleaved with resonators), *Deep Trench* (sparse, dominated by a Sub-Anchor drone) (Round 2, Q6).

## Music & audio

**Scale** — The active pitch set all node pitches quantize to: D Minor Pentatonic (default), C Lydian, F# Hirajoshi, A Dorian.

**Assigned note** — A resonator's pitch within the active scale. On spawn it derives from the node's vertical position (higher on canvas = higher degree); the scroll wheel then steps it across roughly two octaves (Round 2, Q3).

**Voice** — One of 16 polyphonic synthesizer channels on the audio thread: dual detuned oscillators → ADSR → state-variable low-pass → stereo bus.

**Voice stealing** — When all 16 voices sound, the oldest sounding voice is reused (Round 1, Q3).

**AudioCommand** — Message the main thread pushes to the audio thread over the ring buffer: `TriggerNote`, `UpdateParams`.

**Depth** — HUD slider driving the state-variable low-pass cutoff ("underwater" filter).

**Space** — HUD slider driving the stereo ping-pong delay feedback ("space echo").

## Threading

**Main thread** — Runs the 60 FPS loop: window, input, physics, rendering.

**Audio thread** — The cpal real-time callback: pops AudioCommands, drives voices. Must never allocate, lock, or print.

**Ring buffer (rtrb)** — Lock-free SPSC channel between main and audio threads. One-way for commands; audio→main feedback goes via atomics.

## Interface & system

**HUD bar** — The minimal, square-cornered transport bar at the bottom edge of the window: node selector, scale selector, Depth / Space / Pulse Tempo sliders, and the constellation loader. Defaults: Depth 60%, Space 35%, Pulse Tempo 1.0×. Tab collapses it to a thin strip that keeps the active node kind visible (Round 3, Q1–Q3).

**Pause** — The Spacebar state: existing ripples keep decaying while emitters hold their phase (not reset); unpausing resumes mid-beat. A `PAUSED` tag shows in the HUD bar (Round 3, Q4).

**Window** — Opens at 1280×720, resizable, titled "Aetherion"; 16:9 maps cleanly onto the 200×112 wave grid (Round 3, Q6).
