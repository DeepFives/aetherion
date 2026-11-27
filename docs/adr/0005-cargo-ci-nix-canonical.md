# ADR 0005: Plain cargo CI on Ubuntu; Nix as canonical build

Date: 2026-11-27
Status: Accepted

## Context

Milestone 5 calls for a GitHub Actions workflow running `cargo test` and `cargo build --release`. Development happens inside the Nix devShell on NixOS, where the flake is the canonical reproducible environment.

## Decision

CI runs on `ubuntu-latest` with the native libraries from spec §5 installed via apt, executing `cargo test` and `cargo build --release`. The matrix is Linux-only, matching the spec's PipeWire/ALSA target. The Nix derivation (`nix build`) remains the canonical reproducible packaging path.

## Consequences

- Fast, simple CI with no Nix bootstrap cost.
- Some drift risk between the CI environment and the Nix devShell; mitigated by `flake.lock` pinning and the apt package list mirroring spec §5.
- A `nix build` job can be added later if reproducibility in CI becomes a requirement.
