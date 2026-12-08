//! Platform-independent grid geometry.
//!
//! All values are logical (DPI-independent) pixels. Platform hosts convert to
//! physical pixels only when talking to native APIs.

use crate::core::config::{CAPTION_HEIGHT, GRID_GAP, INNER_PADDING, MAX_GRID, MIN_GRID};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(&self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    pub fn inset(&self, amount: f64) -> Rect {
        let amount = amount.max(0.0);
        Rect {
            x: self.x + amount,
            y: self.y + amount,
            width: (self.width - amount * 2.0).max(0.0),
            height: (self.height - amount * 2.0).max(0.0),
        }
    }

    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x && py >= self.y && px < self.right() && py < self.bottom()
    }

    pub fn center(&self) -> (f64, f64) {
        (self.x + self.width / 2.0, self.y + self.height / 2.0)
    }
}

/// Geometry of a single grid cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellGeometry {
    /// Full allocated slot, including gaps/padding.
    pub outer: Rect,
    /// Slot inset by the inner padding. The hover border is drawn on this
    /// rectangle, so it always sits inside the cell padding.
    pub inner: Rect,
    /// Caption strip, present only when the cell has a name and is not zoomed.
    pub caption: Option<Rect>,
    /// Area available for web content / adopted windows.
    pub content: Rect,
    /// Rectangle used for the hover outline.
    pub border: Rect,
}

/// Clamp requested grid dimensions into the supported range.
pub fn clamp_grid(rows: u32, cols: u32) -> (u32, u32) {
    (
        rows.clamp(MIN_GRID, MAX_GRID),
        cols.clamp(MIN_GRID, MAX_GRID),
    )
}

fn split(total: f64, count: usize, gap: f64) -> f64 {
    if count == 0 {
        return 0.0;
    }
    let gaps = gap * (count.saturating_sub(1)) as f64;
    ((total - gaps) / count as f64).max(0.0)
}

/// Compute all cell rectangles for a grid inside `area`.
pub fn compute_grid(area: Rect, rows: u32, cols: u32, captions: &[bool]) -> Vec<CellGeometry> {
    let (rows, cols) = clamp_grid(rows, cols);
    let grid = area.inset(INNER_PADDING);
    let cell_width = split(grid.width, cols as usize, GRID_GAP);
    let cell_height = split(grid.height, rows as usize, GRID_GAP);

    let mut cells = Vec::with_capacity((rows * cols) as usize);
    for row in 0..rows {
        for col in 0..cols {
            let index = (row * cols + col) as usize;
            let outer = Rect::new(
                grid.x + col as f64 * (cell_width + GRID_GAP),
                grid.y + row as f64 * (cell_height + GRID_GAP),
                cell_width,
                cell_height,
            );
            let named = captions.get(index).copied().unwrap_or(true);
            cells.push(cell_geometry(outer, named));
        }
    }
    cells
}

/// Build the geometry of one cell from its outer slot.
pub fn cell_geometry(outer: Rect, has_caption: bool) -> CellGeometry {
    let inner = outer.inset(INNER_PADDING);
    // Keep the hover outline inside the cell padding so it stays visible when
    // a native web view fills `inner`.
    let border = outer.inset(1.0);
    let mut content = inner;
    let mut caption = None;

    if has_caption && inner.height > 0.0 {
        let height = CAPTION_HEIGHT.min(inner.height);
        caption = Some(Rect::new(inner.x, inner.y, inner.width, height));
        content = Rect::new(
            inner.x,
            inner.y + height,
            inner.width,
            (inner.height - height).max(0.0),
        );
    }

    CellGeometry {
        outer,
        inner,
        caption,
        content,
        border,
    }
}

/// Geometry of the single cell shown in zoom mode. The caption is hidden and
/// the cell occupies the whole grid area (inside the outer padding).
pub fn compute_zoom(area: Rect, has_caption: bool) -> CellGeometry {
    let _ = has_caption;
    let inner = area.inset(INNER_PADDING);
    CellGeometry {
        outer: inner,
        inner,
        caption: None,
        content: inner,
        border: inner,
    }
}

/// Return the cell index under a logical point.
pub fn hit_test(cells: &[CellGeometry], x: f64, y: f64) -> Option<usize> {
    cells.iter().position(|cell| cell.outer.contains(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn two_by_two_geometry_is_exact() {
        let area = Rect::new(0.0, 0.0, 1003.0, 603.0);
        let cells = compute_grid(area, 2, 2, &[false, false, false, false]);
        assert_eq!(cells.len(), 4);

        // grid area is 999 x 599 after 2px padding.
        let expected_w = (999.0 - 3.0) / 2.0;
        let expected_h = (599.0 - 3.0) / 2.0;
        assert!(approx(cells[0].outer.width, expected_w));
        assert!(approx(cells[0].outer.height, expected_h));
        assert!(approx(cells[0].outer.x, 2.0));
        assert!(approx(cells[0].outer.y, 2.0));
        assert!(approx(cells[1].outer.x, 2.0 + expected_w + 3.0));
        assert!(approx(cells[2].outer.y, 2.0 + expected_h + 3.0));

        // right/bottom edges line up with the padded grid area.
        assert!(approx(cells[3].outer.right(), 1001.0));
        assert!(approx(cells[3].outer.bottom(), 601.0));
    }

    #[test]
    fn inner_padding_and_gap_are_respected() {
        let area = Rect::new(0.0, 0.0, 600.0, 400.0);
        let cells = compute_grid(area, 3, 3, &[false; 9]);
        let first = cells[0];
        assert!(approx(first.inner.x - first.outer.x, INNER_PADDING));
        assert!(approx(first.inner.y - first.outer.y, INNER_PADDING));
        assert!(approx(cells[1].outer.x - cells[0].outer.right(), GRID_GAP));
        assert!(approx(cells[3].outer.y - cells[0].outer.bottom(), GRID_GAP));
    }

    #[test]
    fn all_supported_row_column_combinations_tile_area() {
        for rows in MIN_GRID..=MAX_GRID {
            for cols in MIN_GRID..=MAX_GRID {
                let area = Rect::new(10.0, 20.0, 1920.0, 1080.0);
                let cells = compute_grid(area, rows, cols, &vec![false; (rows * cols) as usize]);
                assert_eq!(cells.len(), (rows * cols) as usize, "{rows}x{cols}");

                let grid = area.inset(INNER_PADDING);
                assert!(approx(cells[0].outer.x, grid.x));
                assert!(approx(cells[0].outer.y, grid.y));
                assert!(
                    approx(cells.last().unwrap().outer.right(), grid.right()),
                    "{rows}x{cols} right edge"
                );
                assert!(
                    approx(cells.last().unwrap().outer.bottom(), grid.bottom()),
                    "{rows}x{cols} bottom edge"
                );

                for cell in &cells {
                    assert!(cell.outer.width >= 0.0);
                    assert!(cell.outer.height >= 0.0);
                    assert!(cell.content.x >= cell.outer.x);
                    assert!(cell.content.y >= cell.outer.y);
                }
            }
        }
    }

    #[test]
    fn caption_reduces_content_height() {
        let area = Rect::new(0.0, 0.0, 800.0, 600.0);
        let cells = compute_grid(area, 2, 2, &[true, false, false, false]);
        let named = cells[0];
        let caption = named.caption.expect("caption");
        assert!(approx(caption.height, CAPTION_HEIGHT));
        assert!(approx(named.content.y, caption.bottom()));
        assert!(approx(
            named.content.height,
            named.inner.height - CAPTION_HEIGHT
        ));
        assert!(cells[1].caption.is_none());
        assert!(approx(cells[1].content.height, cells[1].inner.height));
    }

    #[test]
    fn caption_is_clamped_in_tiny_cells() {
        let outer = Rect::new(0.0, 0.0, 10.0, 5.0);
        let geometry = cell_geometry(outer, true);
        let caption = geometry.caption.expect("caption");
        assert!(caption.height <= 5.0);
        assert!(geometry.content.height >= 0.0);
    }

    #[test]
    fn zoom_hides_caption_and_fills_grid_area() {
        let area = Rect::new(0.0, 0.0, 1024.0, 768.0);
        let zoom = compute_zoom(area, true);
        assert!(zoom.caption.is_none());
        assert!(approx(zoom.content.x, INNER_PADDING));
        assert!(approx(zoom.content.width, 1024.0 - 2.0 * INNER_PADDING));
        assert!(approx(zoom.content.height, 768.0 - 2.0 * INNER_PADDING));
        assert_eq!(zoom.content, zoom.inner);
    }

    #[test]
    fn hit_test_finds_cell_and_gap_is_dead_space() {
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let cells = compute_grid(area, 2, 2, &[false; 4]);
        assert_eq!(hit_test(&cells, 10.0, 10.0), Some(0));
        assert_eq!(hit_test(&cells, 90.0, 90.0), Some(3));
        assert_eq!(hit_test(&cells, 51.0, 49.4), None); // gap between cells
        assert_eq!(hit_test(&cells, -1.0, 10.0), None);
    }

    #[test]
    fn degenerate_area_does_not_produce_negative_sizes() {
        let cells = compute_grid(Rect::new(0.0, 0.0, 1.0, 1.0), 6, 6, &[false; 36]);
        for cell in cells {
            assert!(cell.inner.width >= 0.0);
            assert!(cell.content.width >= 0.0);
            assert!(cell.content.height >= 0.0);
        }
    }
}
