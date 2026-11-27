# ADR 0004: Ripple collision by radius crossing, once per pass

Date: 2026-11-27
Status: Accepted

## Context

Nodes must react when a ripple's wavefront reaches them. Alternatives considered: continuous overlap testing (re-fires every frame), energy accumulation models, or one trigger per ripple ever.

## Decision

A wavefront strikes a node when the ring's radius sweeps across the node's position. Each node reacts at most once per ring pass: a ripple carries a monotonically increasing id, and a boundary-reflected ring strikes again on its return pass. During a resonator's ~350 ms cooldown it neither plays nor emits.

## Consequences

- Deterministic triggers with no per-frame accumulation logic.
- Reflected rings naturally create echoes — musically desirable given the stereo delay line.
- The cooldown bounds the resonator→ripple→resonator feedback loop.
