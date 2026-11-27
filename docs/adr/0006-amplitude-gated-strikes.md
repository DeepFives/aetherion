# ADR 0006: Amplitude-gated strikes and decaying echoes

Date: 2026-11-27
Status: Accepted

## Context

Playtesting the full field showed runaway feedback: every ripple's wavefront swept the whole canvas, every crossing fired at full strength, and each strike emitted a full-strength secondary ripple. The 350 ms cooldown (ADR-0004) bounds per-node retriggering but not population growth — within seconds all 16 voices saturated (voice stealing cut notes into mush) and the wave grid filled wall-to-wall.

## Decision

1. A wavefront strikes a node only when its amplitude is at or above `STRIKE_THRESHOLD` (0.4). The gate applies to Resonators and Sub-Anchors alike (previously only Sub-Anchors were amplitude-gated).
2. A struck Resonator's secondary ripple inherits `SECONDARY_AMPLITUDE_FACTOR` (0.6) of the striking amplitude: each resonator→ripple→resonator generation is quieter, so cascades die out naturally after a few bounces.
3. At most `MAX_RIPPLES` (48) ripples exist at once; when exceeded, the oldest are culled first.

The 350 ms cooldown stays as specified in ADR-0004; amplitude gating, not cooldown, is the primary cascade bound. The default Constellation (*Orbital Sonar*) was also sparsified: five resonators on a 220 px ring at a 3.0 s beat.

## Consequences

- Sparse, breathing fields: emitters drive the energy; echoes decorate rather than multiply.
- Density is tunable via three named constants (`STRIKE_THRESHOLD`, `SECONDARY_AMPLITUDE_FACTOR`, `MAX_RIPPLES`) — one-line changes.
- Ripple culling is invisible in practice: the oldest ripples are also the most decayed.
