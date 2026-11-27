# Project Spec: *Aetherion* (Generative Space-Water Ambient Synthesizer)

## 1. Overview & Aesthetic Direction
**Aetherion** is a lightweight, real-time generative ambient synthesizer and visual physics sandbox built in Rust.
* **Visual Theme:** Futuristic, deep-space, and bioluminescent water. Pitch-black cosmic background (`#04070D`) with cyan/teal/indigo wave interference ripples, glowing harmonic nodes, and minimal square-cornered HUD overlays (no visual clutter).
* **Core Loop:** Users place harmonic "nodes" onto a 2D liquid canvas. Nodes periodically emit expanding ripples (or emit on collision). When a ripple's wavefront intersects another node—or bounces off the canvas boundary—it triggers a synthesized musical note and spawns a secondary interference ripple, creating evolving, self-playing ambient soundscapes.

---

## 2. Technical Stack & Dependencies
Keep the dependency tree minimal and strictly deterministic:
* **Language:** Rust (2021 edition)
* **Graphics, Windowing & Shaders:** `macroquad` (2D rendering, input handling, custom GLSL fragment shaders for the water surface and bioluminescent glow)
* **Audio Output:** `cpal` (cross-platform low-latency audio stream targeting PipeWire/ALSA on Linux)
* **Thread Communication:** `rtrb` (lock-free, wait-free single-producer/single-consumer ring buffer)
* **DSP / Synthesis:** Pure custom Rust math in `src/audio/dsp.rs` (zero external `.wav`/`.mp3` assets; zero heavy DSP graph crates)

---

## 3. System Architecture (Strict Thread Separation)

```text
┌───────────────────────────────────────────┐
│        Main Thread (60 FPS Loop)          │
│  - macroquad window & input               │
│  - 2D ripple wave propagation & collisions│
│  - GLSL water/glow shader rendering       │
└─────────────────────┬─────────────────────┘
                      │ rtrb::Producer<AudioCommand>
                      │ (Lock-free ring buffer)
                      ▼
┌───────────────────────────────────────────┐
│     Real-Time Audio Thread (cpal)         │
│  - Pops AudioCommands (NoteOn, SetParam)  │
│  - Polyphonic voice allocator (16 voices) │
│  - Oscillators -> Envelope -> Filter ->   │
│    Stereo Ping-Pong Delay -> Soft Clipper │
└───────────────────────────────────────────┘
```

### Critical Concurrency Rules for Agent
1. **Zero allocations or locks on the audio thread:** Never use `Mutex`, `RwLock`, `Vec::push`, or `println!` inside the `cpal` audio callback. Pre-allocate a fixed array of `[Voice; 16]` and a fixed-size delay ring buffer on startup.
2. **One-way command queue:** The main thread pushes `AudioCommand` structs (`TriggerNote { freq_hz, velocity, pan, timbre }`, `UpdateParams { filter_cutoff, delay_feedback, master_gain }`) into `rtrb`. If visual feedback from audio is needed, use a second lock-free `rtrb` channel or `AtomicU32` bitmasks.

---

## 4. Functional Requirements

### A. Interactive Liquid Canvas & Physics (`src/physics/`)
* **Node Types (selectable via keys `1`–`3` or minimal top-bar toggle):**
  1. **Pulse Emitter (Cyan):** Emits a primary ripple on a configurable beat interval (e.g., every 1.5s–4.0s).
  2. **Resonator (Teal/Violet):** Silent until struck by a ripple; upon collision, plays its assigned harmonic note and emits a secondary ripple (with a short cooldown of ~350ms to prevent infinite feedback loops).
  3. **Sub-Anchor (Deep Indigo):** Slow, low-octave drone/swell node triggered by high-energy wave intersections.
* **Controls:**
  * **Left-click empty space:** Spawn active node type.
  * **Left-click + drag existing node:** Move node smoothly across the water surface.
  * **Right-click node:** Remove node.
  * **Scroll wheel on node:** Shift pitch up/down within the active musical scale.
  * **Spacebar:** Pause/resume ripple emission (existing ripples decay naturally).
  * **`C` key:** Clear canvas with a soft fade-out.
* **Ripple Propagation:**
  * Track ripples as expanding rings `(origin, radius, max_radius, amplitude, hue)` plus a 2D heightfield grid (`160x90` or `200x112` simulation cells) passed to a GLSL fragment shader for authentic wave interference, refraction highlights, and bioluminescent decay.

### B. Synthesis & Sound Design (`src/audio/`)
* **Harmonic Scales:** Quantize all node frequencies to selectable ambient scales so every collision sounds musical:
  * *D Minor Pentatonic* (default), *C Lydian* (dreamy/space), *F# Hirajoshi* (glassy/water), *A Dorian*.
* **Voice Architecture (16-voice polyphony):**
  * Dual detuned oscillators (Sine + Triangle blend) with slow LFO pitch drift for warmth.
  * Smooth ADSR envelope (soft attack `15ms–80ms`, long exponential release `1.2s–3.5s` to mimic water/sonar decay).
  * State-variable Low-Pass Filter ("Underwater Depth" slider) modulating cutoff frequency.
  * Stereo Ping-Pong Delay line ("Space Echo" slider) with damped feedback for spaciousness.
  * `tanh` soft-clipper on master output so overlapping chords never clip harshly.

### C. Minimal HUD (`src/ui/`)
* Collapsible/minimal top or bottom bar with square corners (`0px` border radius) and high-contrast monospace labels:
  * **Node Selector:** `[1] Emitter` `[2] Resonator` `[3] Sub`
  * **Scale Selector:** `< D Min Pentatonic >`
  * **3 Sliders:** `Depth (Filter)` | `Space (Delay)` | `Pulse Tempo`
  * **Preset Constellations:** 3 built-in starter patterns (`Orbital Sonar`, `Tidal Polyrhythm`, `Deep Trench`) so the user hears sound immediately on launch.

---

## 5. NixOS & Repository Structure

```text
aetherion/
├── flake.nix              # Declarative Nix devShell + buildRustPackage
├── Cargo.toml
├── SPEC.md                # This specification
└── src/
    ├── main.rs            # Window setup, macroquad main loop, preset loader
    ├── state.rs           # Shared types, scales, presets, AudioCommand enum
    ├── audio/
    │   ├── mod.rs         # cpal stream initialization & thread setup
    │   └── dsp.rs         # Oscillators, ADSR, SVF filter, stereo delay
    ├── physics/
    │   ├── mod.rs         # Node & ripple collision detection
    │   └── wave_grid.rs   # 2D wave equation grid for shader uniform texture
    └── ui/
        ├── mod.rs         # Minimal square-cornered HUD controls
        └── water.glsl     # GLSL fragment shader for ripples & glow
```

### Nix Flake Requirements (`flake.nix`)
Ensure the Nix `devShell` and `packages.default` include all native Linux graphics and audio libraries required by `macroquad` and `cpal`:
* `rustc`, `cargo`, `pkg-config`
* `alsa-lib`, `libjack2` (or PipeWire ALSA compatibility)
* `libGL`, `libxkbcommon`, `wayland`, `xorg.libX11`, `xorg.libXi`, `xorg.libXcursor`

---

## 6. Phased Implementation Plan (For the Agent)
Build and verify in strict increments—run `cargo check` and test audio/visuals at each milestone:

* **Milestone 1 (Audio Engine & Nix Shell):** Set up `flake.nix` and `Cargo.toml`. Implement `cpal` + `rtrb` + a single sine/envelope voice. Verify pressing `Space` plays a clean, click-free chord on Linux.
* **Milestone 2 (Canvas, Nodes & Collision Math):** Implement node placement, dragging, expanding ring physics, and ripple-to-node collision triggers mapped to the D Minor Pentatonic scale.
* **Milestone 3 (DSP Polish & Presets):** Add the state-variable low-pass filter, stereo ping-pong delay, `tanh` limiter, and 3 starter presets.
* **Milestone 4 (GLSL Water Shader & HUD):** Replace flat circles with the 2D wave interference heightfield + GLSL bioluminescent shader and minimal HUD controls.
* **Milestone 5 (Packaging):** Finalize `nix build` derivation in `flake.nix` and add a GitHub Actions CI workflow (`cargo test` + `cargo build --release`).
