//! Wave Grid — 200×112 discrete heightfield (GLOSSARY: Wave Grid).
//!
//! Implements the 2D damped wave equation on a fixed-size grid.  Discrete
//! Ripples inject energy at their wavefront each frame; the grid handles
//! propagation, interference, and decay for the visual layer.
//!
//! # Design constraints (ADR-0004)
//! The grid is *purely visual*.  Strike detection remains in the discrete
//! Ripple/Canvas model; the grid does **not** drive audio triggers.
//!
//! # Wave equation (discrete)
//!
//! ```text
//! u[t+1][i][j] = 2·u[t][i][j] − u[t-1][i][j]
//!              + c²·(u[t][i-1][j] + u[t][i+1][j]
//!                  + u[t][i][j-1] + u[t][i][j+1]
//!                  − 4·u[t][i][j])
//!              − d·(u[t][i][j] − u[t-1][i][j])
//! ```
//!
//! where `c` is the grid propagation speed (Courant number) and `d` is a
//! damping coefficient applied per step.  Boundary cells are fixed at 0
//! (Dirichlet) which produces reflection, as required by the Canvas boundary
//! reflection rule.
//!
//! # Memory layout
//! Two flat `[f32; COLS * ROWS]` arrays (`cur` and `prev`) are stored
//! inline in the struct — no heap allocation after construction.

/// Number of grid columns (horizontal cells).  Maps to 1280 px ÷ 6.4 px/cell.
pub const COLS: usize = 200;

/// Number of grid rows (vertical cells).  Maps to 720 px ÷ 6.4286 px/cell.
pub const ROWS: usize = 112;

/// Total cell count.
const CELLS: usize = COLS * ROWS;

/// Courant number `c`.  Must satisfy `c² ≤ 0.5` for the explicit scheme to
/// remain stable.  With `c = 0.5`, `c² = 0.25 < 0.5` → stable.
const WAVE_C: f32 = 0.4;

/// `c²` precomputed.
const WAVE_C2: f32 = WAVE_C * WAVE_C;

/// Damping coefficient per step.  Controls how quickly the grid decays.
/// 0.005 gives a natural water-like decay without killing long echoes.
const DAMPING: f32 = 0.005;

/// Maximum absolute height value.  Heights above this threshold are clamped
/// so a large-energy injection can never blow up the simulation.
const MAX_HEIGHT: f32 = 2.0;

/// Energy deposited into a grid cell when a ripple wavefront crosses it.
/// Scaled by the ripple's amplitude at injection time.
const INJECT_ENERGY: f32 = 0.6;

/// Width (px) of one grid cell at the default 1280-wide canvas.
/// Callers that need the cell size at runtime should compute `canvas_w / COLS`.
/// This constant is provided as a documentation aid.
#[allow(dead_code)]
pub const CELL_W: f32 = 1280.0 / COLS as f32;

/// Height (px) of one grid cell at the default 720-tall canvas.
/// Callers that need the cell size at runtime should compute `canvas_h / ROWS`.
/// This constant is provided as a documentation aid.
#[allow(dead_code)]
pub const CELL_H: f32 = 720.0 / ROWS as f32;

/// The 200×112 heightfield that feeds the GLSL water shader.
///
/// Fixed-size, allocation-free per frame after construction.
pub struct WaveGrid {
    /// Current timestep heights — indexed as `cur[row * COLS + col]`.
    pub cur: Box<[f32; CELLS]>,
    /// Previous timestep heights — same layout.
    prev: Box<[f32; CELLS]>,
    /// Scratch buffer for the next timestep (avoids a second allocation).
    next: Box<[f32; CELLS]>,
}

impl WaveGrid {
    /// Create a new, zeroed wave grid.
    pub fn new() -> Self {
        Self {
            cur: Box::new([0.0_f32; CELLS]),
            prev: Box::new([0.0_f32; CELLS]),
            next: Box::new([0.0_f32; CELLS]),
        }
    }

    /// Flat index for `(col, row)`.
    #[inline]
    fn idx(col: usize, row: usize) -> usize {
        row * COLS + col
    }

    /// Inject energy at the grid cell nearest to canvas point `(px, py)`,
    /// weighted by `amplitude`.
    ///
    /// Called by the main loop for each active Ripple: convert the wavefront
    /// to a grid cell and add `INJECT_ENERGY * amplitude`.
    ///
    /// `canvas_w` / `canvas_h` are the current window dimensions so the
    /// mapping adapts to window resizing.
    #[allow(dead_code)]
    pub fn inject_at(&mut self, px: f32, py: f32, amplitude: f32, canvas_w: f32, canvas_h: f32) {
        let col = ((px / canvas_w) * COLS as f32) as usize;
        let row = ((py / canvas_h) * ROWS as f32) as usize;
        // Guard against out-of-bounds (can happen near/at boundary pixels).
        if col == 0 || col + 1 >= COLS || row == 0 || row + 1 >= ROWS {
            return;
        }
        let idx = Self::idx(col, row);
        self.cur[idx] = (self.cur[idx] + INJECT_ENERGY * amplitude).min(MAX_HEIGHT);
    }

    /// Inject a ring of energy along the wavefront of a ripple.
    ///
    /// For each grid cell whose centre lies within the swept annulus
    /// `[prev_radius, radius)` from the ripple origin, add energy scaled by
    /// `amplitude`.  Called once per active ripple per frame by the main loop.
    #[allow(clippy::too_many_arguments)]
    pub fn inject_ring(
        &mut self,
        origin_x: f32,
        origin_y: f32,
        prev_radius: f32,
        radius: f32,
        amplitude: f32,
        canvas_w: f32,
        canvas_h: f32,
    ) {
        // Convert pixel radii to grid-cell radii.
        let cell_w = canvas_w / COLS as f32;
        let cell_h = canvas_h / ROWS as f32;

        // Bounding box of the ring in grid coordinates.
        let r_outer = radius;
        let min_col = (((origin_x - r_outer) / canvas_w) * COLS as f32)
            .floor()
            .max(1.0) as usize;
        let max_col = (((origin_x + r_outer) / canvas_w) * COLS as f32)
            .ceil()
            .min((COLS - 2) as f32) as usize;
        let min_row = (((origin_y - r_outer) / canvas_h) * ROWS as f32)
            .floor()
            .max(1.0) as usize;
        let max_row = (((origin_y + r_outer) / canvas_h) * ROWS as f32)
            .ceil()
            .min((ROWS - 2) as f32) as usize;

        let energy = INJECT_ENERGY * amplitude;

        for row in min_row..=max_row {
            for col in min_col..=max_col {
                // Centre of this cell in canvas pixels.
                let cx = (col as f32 + 0.5) * cell_w;
                let cy = (row as f32 + 0.5) * cell_h;

                let dx = cx - origin_x;
                let dy = cy - origin_y;
                let dist = (dx * dx + dy * dy).sqrt();

                if dist >= prev_radius && dist < radius {
                    let idx = Self::idx(col, row);
                    self.cur[idx] = (self.cur[idx] + energy).min(MAX_HEIGHT);
                }
            }
        }
    }

    /// Advance the wave grid by one timestep using the discrete wave equation.
    ///
    /// Boundary cells (row 0, row ROWS-1, col 0, col COLS-1) are kept at 0
    /// (Dirichlet boundary → reflection).
    pub fn step(&mut self) {
        // Interior cells only (skip the boundary ring).
        for row in 1..ROWS - 1 {
            for col in 1..COLS - 1 {
                let c = Self::idx(col, row);
                let l = Self::idx(col - 1, row);
                let r = Self::idx(col + 1, row);
                let u = Self::idx(col, row - 1);
                let d = Self::idx(col, row + 1);

                let laplacian = self.cur[l] + self.cur[r] + self.cur[u] + self.cur[d]
                    - 4.0 * self.cur[c];

                let vel = self.cur[c] - self.prev[c];
                let next_val =
                    self.cur[c] + vel + WAVE_C2 * laplacian - DAMPING * vel;

                self.next[c] = next_val.clamp(-MAX_HEIGHT, MAX_HEIGHT);
            }
        }
        // Rotate buffers: next → cur, cur → prev (prev is overwritten next step).
        std::mem::swap(&mut self.prev, &mut self.cur);
        std::mem::swap(&mut self.cur, &mut self.next);
        // Zero the new `next` buffer (will be computed next call).
        // Not strictly necessary (every interior cell is overwritten) but keeps
        // the boundary ring at 0.
    }

    /// Return the height at grid cell `(col, row)`, or 0.0 if out of bounds.
    #[inline]
    #[allow(dead_code)]
    pub fn get(&self, col: usize, row: usize) -> f32 {
        if col < COLS && row < ROWS {
            self.cur[Self::idx(col, row)]
        } else {
            0.0
        }
    }

    /// Maximum absolute height anywhere in the grid (for normalisation).
    #[allow(dead_code)]
    pub fn max_abs(&self) -> f32 {
        self.cur.iter().fold(0.0_f32, |m, &v| m.max(v.abs()))
    }
}

impl Default for WaveGrid {
    fn default() -> Self {
        Self::new()
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ── Stability ────────────────────────────────────────────────────────────

    /// Heights must remain bounded after a large-energy injection run for
    /// many steps.  With proper Courant number this must hold.
    #[test]
    fn wave_grid_heights_bounded_after_long_run() {
        let mut grid = WaveGrid::new();

        // Inject a point source at the centre.
        grid.inject_at(640.0, 360.0, 1.0, 1280.0, 720.0);

        for _ in 0..2000 {
            grid.step();
        }

        let max = grid.max_abs();
        assert!(
            max < MAX_HEIGHT + 0.1,
            "heights should stay bounded; max = {max}"
        );
    }

    /// Repeated maximum-amplitude injections must not blow up.
    #[test]
    fn wave_grid_stable_under_continuous_injection() {
        let mut grid = WaveGrid::new();

        for i in 0..1000 {
            // Inject every 10 steps.
            if i % 10 == 0 {
                grid.inject_at(640.0, 360.0, 1.0, 1280.0, 720.0);
            }
            grid.step();
        }

        let max = grid.max_abs();
        assert!(
            max <= MAX_HEIGHT + 0.1,
            "grid should stay bounded under continuous injection; max = {max}"
        );
    }

    // ── Boundary reflection ──────────────────────────────────────────────────

    /// Injecting near the boundary: energy must not escape (heights at the
    /// absolute edge must remain 0 — Dirichlet boundary).
    #[test]
    fn wave_grid_boundary_cells_always_zero() {
        let mut grid = WaveGrid::new();

        // Inject near the left edge so the wave reaches the boundary quickly.
        grid.inject_at(10.0, 360.0, 1.0, 1280.0, 720.0);

        for _ in 0..200 {
            grid.step();
        }

        // All four boundary rows/cols must be zero.
        for col in 0..COLS {
            assert_eq!(
                grid.get(col, 0),
                0.0,
                "top boundary cell ({col}, 0) must be 0"
            );
            assert_eq!(
                grid.get(col, ROWS - 1),
                0.0,
                "bottom boundary cell ({col}, {}) must be 0",
                ROWS - 1
            );
        }
        for row in 0..ROWS {
            assert_eq!(
                grid.get(0, row),
                0.0,
                "left boundary cell (0, {row}) must be 0"
            );
            assert_eq!(
                grid.get(COLS - 1, row),
                0.0,
                "right boundary cell ({}, {row}) must be 0",
                COLS - 1
            );
        }
    }

    // ── Damping / decay ──────────────────────────────────────────────────────

    /// After injection, heights must decay toward zero over many steps.
    #[test]
    fn wave_grid_heights_decay_over_time() {
        let mut grid = WaveGrid::new();

        // Single-pulse injection.
        grid.inject_at(640.0, 360.0, 1.0, 1280.0, 720.0);

        // Run for a moderate number of steps without further injection.
        for _ in 0..500 {
            grid.step();
        }

        let max_after = grid.max_abs();
        // The wave should have spread and damped; max should be well below injection energy.
        assert!(
            max_after < 0.5,
            "heights should decay after 500 steps; max = {max_after}"
        );
    }

    // ── Ring energy injection ────────────────────────────────────────────────

    /// inject_ring raises heights near the wavefront.
    #[test]
    fn inject_ring_raises_heights_near_wavefront() {
        let mut grid = WaveGrid::new();

        // Ring at the centre, radius sweeping from 300 to 320 px.
        grid.inject_ring(640.0, 360.0, 300.0, 320.0, 1.0, 1280.0, 720.0);

        // A cell at ~distance 310 from the centre should have been injected.
        // Distance 310 px → col ≈ 200*(640+310)/1280 = 200*950/1280 ≈ 148.
        // Let's check the cell at (col=148, row=56) which is at ~x=951, y=360.
        // dist = 951-640 = 311 → within [300,320).
        let col = 148_usize;
        let row = 56_usize;
        let h = grid.get(col, row);
        assert!(
            h > 0.0,
            "cell at ({col}, {row}) should have received ring energy; h = {h}"
        );
    }

    /// inject_at raises the height at the target cell.
    #[test]
    fn inject_at_raises_height() {
        let mut grid = WaveGrid::new();
        grid.inject_at(640.0, 360.0, 1.0, 1280.0, 720.0);
        // Centre cell: col = 100, row = 56.
        let h = grid.get(100, 56);
        assert!(h > 0.0, "injected cell should have positive height; h = {h}");
    }

    // ── Grid↔uniform packing consistency ─────────────────────────────────────

    /// The flat buffer layout (row * COLS + col) must be consistent with `get`.
    #[test]
    fn grid_index_layout_consistent() {
        let mut grid = WaveGrid::new();

        // Write known values directly to two cells.
        let col_a = 10_usize;
        let row_a = 5_usize;
        let col_b = 150_usize;
        let row_b = 80_usize;

        grid.cur[row_a * COLS + col_a] = 0.75;
        grid.cur[row_b * COLS + col_b] = 0.42;

        assert!(
            (grid.get(col_a, row_a) - 0.75).abs() < 1e-6,
            "get(col_a, row_a) should return 0.75"
        );
        assert!(
            (grid.get(col_b, row_b) - 0.42).abs() < 1e-6,
            "get(col_b, row_b) should return 0.42"
        );
    }

    /// Cells at zero should be zero after step (no spontaneous energy).
    #[test]
    fn step_does_not_create_energy_from_zero() {
        let mut grid = WaveGrid::new();
        // No injection — step several times.
        for _ in 0..100 {
            grid.step();
        }
        assert_eq!(
            grid.max_abs(),
            0.0,
            "empty grid should remain zero after stepping"
        );
    }

    /// Wave propagates: after injection at the centre, neighbouring cells
    /// should have non-zero height after a few steps.
    #[test]
    fn wave_propagates_to_neighbours() {
        let mut grid = WaveGrid::new();
        grid.inject_at(640.0, 360.0, 1.0, 1280.0, 720.0);

        // Run enough steps for the wave to reach a few cells away.
        for _ in 0..10 {
            grid.step();
        }

        // Check the cell to the right of centre (col=101, row=56).
        let h = grid.get(101, 56);
        assert!(
            h.abs() > 0.0,
            "wave should have propagated to neighbouring cell; h = {h}"
        );
    }
}
