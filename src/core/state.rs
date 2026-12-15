//! Persisted application state: nine layouts, each with a grid of cells.

use serde::{Deserialize, Serialize};

use crate::core::cell::Cell;
use crate::core::config::{DEFAULT_COLS, DEFAULT_ROWS, MAX_GRID, MAX_LAYOUTS, MIN_GRID};
use crate::core::layout::clamp_grid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayoutSet {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default = "default_rows")]
    pub rows: u32,
    #[serde(default = "default_cols")]
    pub cols: u32,
    #[serde(default)]
    pub cells: Vec<Cell>,
}

fn default_rows() -> u32 {
    DEFAULT_ROWS
}

fn default_cols() -> u32 {
    DEFAULT_COLS
}

impl Default for LayoutSet {
    fn default() -> Self {
        Self {
            name: String::new(),
            rows: DEFAULT_ROWS,
            cols: DEFAULT_COLS,
            cells: vec![Cell::default(); (DEFAULT_ROWS * DEFAULT_COLS) as usize],
        }
    }
}

impl LayoutSet {
    pub fn empty(rows: u32, cols: u32) -> Self {
        let (rows, cols) = clamp_grid(rows, cols);
        Self {
            name: String::new(),
            rows,
            cols,
            cells: vec![Cell::default(); (rows * cols) as usize],
        }
    }

    pub fn cell_count(&self) -> usize {
        (self.rows * self.cols) as usize
    }

    pub fn ensure_cell_count(&mut self) -> bool {
        let mut changed = false;
        let (rows, cols) = clamp_grid(self.rows, self.cols);
        if rows != self.rows || cols != self.cols {
            self.rows = rows;
            self.cols = cols;
            changed = true;
        }
        let wanted = self.cell_count();
        if self.cells.len() < wanted {
            self.cells.resize(wanted, Cell::default());
            changed = true;
        } else if self.cells.len() > wanted {
            self.cells.truncate(wanted);
            changed = true;
        }
        changed
    }

    pub fn resize(&mut self, rows: u32, cols: u32) {
        self.rows = rows;
        self.cols = cols;
        self.ensure_cell_count();
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppState {
    #[serde(default = "default_current")]
    pub current: u32,
    #[serde(default)]
    pub sets: Vec<LayoutSet>,
    #[serde(default = "default_toolbar_visible")]
    pub toolbar_visible: bool,
}

fn default_current() -> u32 {
    1
}

fn default_toolbar_visible() -> bool {
    true
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            current: 1,
            sets: vec![LayoutSet::default()],
            toolbar_visible: true,
        }
    }
}

/// Describes what normalization repaired. Used to warn the user without ever
/// failing to start because of invalid persisted data.
#[derive(Clone, Debug, Default)]
pub struct NormalizationReport {
    pub warnings: Vec<String>,
}

impl AppState {
    /// Repair dimensions, cell counts and missing layouts. This never fails.
    pub fn normalize(&mut self) -> NormalizationReport {
        let mut report = NormalizationReport::default();

        if self.current == 0 || self.current > MAX_LAYOUTS {
            report.warnings.push(format!(
                "Saved layout number {} was invalid; using 1.",
                self.current
            ));
            self.current = 1;
        }

        if self.sets.is_empty() {
            report
                .warnings
                .push("Saved state had no layouts; created a default layout.".into());
            self.sets.push(LayoutSet::default());
        }

        if self.sets.len() > MAX_LAYOUTS as usize {
            report
                .warnings
                .push("Saved state had more than 9 layouts; extra layouts were dropped.".into());
            self.sets.truncate(MAX_LAYOUTS as usize);
        }

        while self.sets.len() < self.current as usize {
            self.sets.push(LayoutSet::default());
        }

        for (index, set) in self.sets.iter_mut().enumerate() {
            let before = (set.rows, set.cols, set.cells.len());
            let changed = set.ensure_cell_count();
            if changed {
                report.warnings.push(format!(
                    "Layout {} had invalid dimensions or cell count ({:?}); repaired to {}x{} with {} cells.",
                    index + 1,
                    before,
                    set.rows,
                    set.cols,
                    set.cells.len()
                ));
            }
            if set.rows < MIN_GRID
                || set.rows > MAX_GRID
                || set.cols < MIN_GRID
                || set.cols > MAX_GRID
            {
                report.warnings.push(format!(
                    "Layout {} dimensions were out of range.",
                    index + 1
                ));
            }
        }

        report
    }

    pub fn current_layout(&self) -> &LayoutSet {
        self.layout(self.current).unwrap_or(&self.sets[0])
    }

    pub fn current_name(&self) -> String {
        let layout = self.current_layout();
        let name = layout.name.trim();
        if name.is_empty() {
            format!("Layout {}", self.current)
        } else {
            name.to_string()
        }
    }

    pub fn current_layout_mut(&mut self) -> &mut LayoutSet {
        let index =
            (self.current.saturating_sub(1) as usize).min(self.sets.len().saturating_sub(1));
        &mut self.sets[index]
    }

    pub fn layout(&self, number: u32) -> Option<&LayoutSet> {
        if number == 0 {
            return None;
        }
        self.sets.get((number - 1) as usize)
    }

    pub fn layout_mut(&mut self, number: u32) -> Option<&mut LayoutSet> {
        if number == 0 {
            return None;
        }
        self.sets.get_mut((number - 1) as usize)
    }

    /// Return a layout, creating a default 2x2 one if the slot is missing.
    pub fn ensure_layout(&mut self, number: u32) -> &mut LayoutSet {
        let number = number.clamp(1, MAX_LAYOUTS);
        while self.sets.len() < number as usize {
            self.sets.push(LayoutSet::default());
        }
        self.sets
            .get_mut((number - 1) as usize)
            .expect("layout index was just ensured")
    }

    pub fn set_grid(&mut self, rows: u32, cols: u32) {
        let layout = self.current_layout_mut();
        layout.resize(rows, cols);
    }

    pub fn cell(&self, index: usize) -> Option<&Cell> {
        self.current_layout().cells.get(index)
    }

    pub fn cell_mut(&mut self, index: usize) -> Option<&mut Cell> {
        self.current_layout_mut().cells.get_mut(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_repairs_invalid_dimensions_and_counts() {
        let mut state = AppState {
            current: 12,
            sets: vec![LayoutSet {
                name: String::new(),
                rows: 0,
                cols: 99,
                cells: vec![Cell::default(); 2],
            }],
            toolbar_visible: true,
        };
        let report = state.normalize();
        assert_eq!(state.current, 1);
        let set = &state.sets[0];
        assert_eq!((set.rows, set.cols), (1, 6));
        assert_eq!(set.cells.len(), 6);
        assert!(!report.warnings.is_empty());
    }

    #[test]
    fn ensure_layout_creates_default() {
        let mut state = AppState::default();
        let layout = state.ensure_layout(5);
        assert_eq!(layout.rows, 2);
        assert_eq!(layout.cols, 2);
        assert_eq!(layout.cells.len(), 4);
        assert!(state.layout(4).is_some());
    }

    #[test]
    fn resizing_preserves_existing_cells() {
        let mut state = AppState::default();
        state.cell_mut(0).unwrap().kind = "web".into();
        state.cell_mut(0).unwrap().target = "https://example.com".into();
        state.set_grid(3, 3);
        assert_eq!(state.current_layout().cells.len(), 9);
        assert_eq!(state.cell(0).unwrap().target, "https://example.com");
        state.set_grid(1, 1);
        assert_eq!(state.current_layout().cells.len(), 1);
        assert_eq!(state.cell(0).unwrap().target, "https://example.com");
    }
}
