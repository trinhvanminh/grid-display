//! JSON persistence. Loading never fails: missing or corrupt files fall back
//! to a default state and a warning that can be surfaced in the UI.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tracing::{info, warn};

use crate::core::state::AppState;

#[derive(Debug)]
pub struct LoadedState {
    pub state: AppState,
    pub warnings: Vec<String>,
}

pub struct Persistence {
    path: PathBuf,
}

impl Persistence {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn load(&self) -> LoadedState {
        match load_state(&self.path) {
            Ok(loaded) => loaded,
            Err(error) => {
                warn!(path = %self.path.display(), %error, "could not load state");
                LoadedState {
                    state: AppState::default(),
                    warnings: vec![format!("Could not load saved state: {error}")],
                }
            }
        }
    }

    pub fn save(&self, state: &AppState) -> Result<()> {
        save_state(&self.path, state)
    }
}

fn load_state(path: &Path) -> Result<LoadedState> {
    let mut warnings = Vec::new();
    if !path.exists() {
        info!(path = %path.display(), "no state file; starting fresh");
        return Ok(LoadedState {
            state: AppState::default(),
            warnings,
        });
    }

    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let parsed: Result<AppState, _> = serde_json::from_slice(&bytes);
    let mut state = match parsed {
        Ok(state) => state,
        Err(error) => {
            warnings.push(format!(
                "Saved state was corrupt and has been reset ({error})."
            ));
            let backup = corrupt_backup_path(path);
            if let Err(rename_error) = fs::rename(path, &backup) {
                warn!(%rename_error, "could not move corrupt state file aside");
            } else {
                info!(backup = %backup.display(), "corrupt state file preserved");
            }
            AppState::default()
        }
    };

    let report = state.normalize();
    warnings.extend(report.warnings);
    Ok(LoadedState { state, warnings })
}

fn corrupt_backup_path(path: &Path) -> PathBuf {
    let mut candidate = path.with_extension("json.corrupt");
    let mut counter = 1;
    while candidate.exists() {
        candidate = path.with_extension(format!("json.corrupt-{counter}"));
        counter += 1;
    }
    candidate
}

fn save_state(path: &Path, state: &AppState) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating config directory {}", parent.display()))?;
    }

    let json = serde_json::to_vec_pretty(state).context("serializing state")?;
    let tmp = path.with_extension("json.tmp");

    {
        let mut file = fs::File::create(&tmp)
            .with_context(|| format!("creating temporary state {}", tmp.display()))?;
        file.write_all(&json).context("writing state")?;
        file.sync_all().context("syncing state")?;
    }

    // `rename` replaces atomically on Unix. Windows does not replace an
    // existing destination, so remove it first there.
    #[cfg(target_os = "windows")]
    {
        if path.exists() {
            fs::remove_file(path).with_context(|| format!("replacing state {}", path.display()))?;
        }
    }

    fs::rename(&tmp, path)
        .with_context(|| format!("installing state {} -> {}", tmp.display(), path.display()))?;
    Ok(())
}

/// Convenience used by tests and reset flows.
pub fn load_or_default(path: &Path) -> AppState {
    Persistence::new(path).load().state
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::cell::Cell;
    use crate::core::config::{DEFAULT_COLS, DEFAULT_ROWS};

    #[test]
    fn missing_file_yields_default_without_warning() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let loaded = Persistence::new(&path).load();
        assert_eq!(loaded.state.current, 1);
        assert_eq!(loaded.state.current_layout().rows, DEFAULT_ROWS);
        assert_eq!(loaded.state.current_layout().cols, DEFAULT_COLS);
        assert!(loaded.warnings.is_empty());
    }

    #[test]
    fn roundtrip_preserves_cells_and_unknown_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join("state.json");
        let persistence = Persistence::new(&path);

        let mut state = AppState {
            current: 2,
            ..Default::default()
        };
        let layout = state.ensure_layout(2);
        layout.resize(2, 3);
        layout.cells[1] = Cell::web("https://example.com");
        layout.cells[1].title = "Example".into();
        layout.cells[1]
            .extra
            .insert("future".into(), serde_json::Value::from(true));
        layout.cells[4] = Cell::program("/usr/bin/firefox");

        persistence.save(&state).unwrap();
        let loaded = persistence.load();
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.state.current, 2);
        let layout = loaded.state.layout(2).unwrap();
        assert_eq!((layout.rows, layout.cols), (2, 3));
        assert_eq!(layout.cells[1].target, "https://example.com");
        assert_eq!(layout.cells[1].extra.get("future").unwrap(), true);
        assert_eq!(layout.cells[4].target, "/usr/bin/firefox");
    }

    #[test]
    fn corrupt_json_is_backed_up_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        fs::write(&path, b"{ this is not json").unwrap();

        let loaded = Persistence::new(&path).load();
        assert_eq!(loaded.state.current, 1);
        assert!(
            loaded.warnings.iter().any(|w| w.contains("corrupt")),
            "{:?}",
            loaded.warnings
        );
        assert!(!path.exists());
        let backups: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("corrupt"))
            .collect();
        assert_eq!(backups.len(), 1);
    }

    #[test]
    fn invalid_dimensions_and_cell_counts_are_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        fs::write(
            &path,
            r#"{"current":1,"sets":[{"rows":99,"cols":0,"cells":[]},{"rows":2,"cols":2,"cells":[]}]}"#,
        )
        .unwrap();
        let loaded = Persistence::new(&path).load();
        assert_eq!(loaded.state.sets.len(), 2);
        let layout = &loaded.state.sets[0];
        assert_eq!((layout.rows, layout.cols), (6, 1));
        assert_eq!(layout.cells.len(), 6);
        assert!(!loaded.warnings.is_empty());

        // save the repaired state and ensure it loads cleanly.
        Persistence::new(&path).save(&loaded.state).unwrap();
        let again = Persistence::new(&path).load();
        assert!(again.warnings.is_empty());
    }

    #[test]
    fn empty_file_is_treated_as_corrupt() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        fs::write(&path, b"").unwrap();
        let loaded = Persistence::new(&path).load();
        assert!(!loaded.warnings.is_empty());
        assert_eq!(loaded.state.current_layout().cells.len(), 4);
    }
}
