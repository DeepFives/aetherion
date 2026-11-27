# ADR 0001: rtrb lock-free ring buffer for audio IPC

Date: 2026-11-27
Status: Accepted

## Context

The cpal audio callback runs on a real-time thread with a hard budget: no allocations, no locks, no syscalls, no printing. The main thread must still deliver note and parameter events to it, and occasionally learn things back.

## Decision

All main→audio communication goes through a single `rtrb::Producer<AudioCommand>` SPSC ring buffer. Feedback audio→main uses a second rtrb channel or `AtomicU32` bitmasks — never shared locks. When the ring is full, the producer drops the new command rather than blocking or retrying.

## Consequences

- Zero allocations and zero locks inside the audio callback; violating this is a review blocker.
- All state the audio thread needs is pre-allocated at startup (fixed `[Voice; 16]`, fixed-size delay buffer).
- Commands are fire-and-forget: under load the newest commands are dropped, which degrades to missed notes rather than audio dropouts.
