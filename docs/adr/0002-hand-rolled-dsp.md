# ADR 0002: Hand-rolled DSP instead of DSP-graph crates

Date: 2026-11-27
Status: Accepted

## Context

Aetherion needs dual detuned oscillators, ADSR envelopes, a state-variable low-pass filter, a stereo ping-pong delay, and `tanh` soft clipping. The spec demands a minimal, strictly deterministic dependency tree with zero audio assets.

## Decision

All synthesis is pure custom Rust in `src/audio/dsp.rs`. No DSP framework or graph crates; no `.wav`/`.mp3` assets.

## Consequences

- Full control over the real-time characteristics of every DSP block (allocation-free, branch-light).
- Correctness is our responsibility: each DSP block is unit-tested by us, not by a crate's test suite.
- The voice architecture stays bespoke (Sine+Triangle blend with slow LFO pitch drift).
