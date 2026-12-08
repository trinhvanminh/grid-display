//! Keeps the display and system awake while Grid Display is running.
//!
//! `SetThreadExecutionState` is thread-scoped state on Windows: the flag stays
//! in effect until it is cleared by this thread, so it is explicitly released
//! during shutdown (the process exits without running destructors).

use tracing::warn;
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    EXECUTION_STATE,
};

pub struct PowerHold {
    active: bool,
}

impl PowerHold {
    pub fn acquire() -> Self {
        let flags = EXECUTION_STATE(ES_CONTINUOUS.0 | ES_DISPLAY_REQUIRED.0 | ES_SYSTEM_REQUIRED.0);
        let previous = unsafe { SetThreadExecutionState(flags) };
        if previous.0 == 0 {
            warn!("could not request display/system wake state");
            Self { active: false }
        } else {
            Self { active: true }
        }
    }

    /// Clear the wake request. Safe to call more than once.
    pub fn release(&mut self) {
        if self.active {
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            self.active = false;
        }
    }
}

impl Drop for PowerHold {
    fn drop(&mut self) {
        self.release();
    }
}
