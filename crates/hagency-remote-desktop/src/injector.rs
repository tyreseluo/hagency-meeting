use crate::{DisplayBounds, RemoteInputEvent};
use std::{collections::VecDeque, sync::Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InjectorError {
    AccessibilityPermissionRequired,
    InvalidInput,
    UnsupportedKey,
    ClipboardUnavailable,
    NativeFailure,
}
impl std::fmt::Display for InjectorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for InjectorError {}

pub trait DesktopInputInjector: Send + Sync {
    fn is_accessibility_trusted(&self) -> bool;
    fn inject(&self, event: &RemoteInputEvent, display: DisplayBounds)
        -> Result<(), InjectorError>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordedInput {
    pub pixel: Option<(i32, i32)>,
    pub event: RemoteInputEvent,
}

pub struct RecordingDryRunInjector {
    capacity: usize,
    records: Mutex<VecDeque<RecordedInput>>,
}
impl Default for RecordingDryRunInjector {
    fn default() -> Self {
        Self::new(256)
    }
}
impl RecordingDryRunInjector {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.clamp(1, 4096),
            records: Mutex::default(),
        }
    }
    pub fn drain(&self) -> Vec<RecordedInput> {
        self.records.lock().unwrap().drain(..).collect()
    }
}
impl DesktopInputInjector for RecordingDryRunInjector {
    fn is_accessibility_trusted(&self) -> bool {
        true
    }
    fn inject(
        &self,
        event: &RemoteInputEvent,
        display: DisplayBounds,
    ) -> Result<(), InjectorError> {
        if !event.valid() {
            return Err(InjectorError::InvalidInput);
        }
        let pixel = event
            .target()
            .map(|(x, y)| display.map(x, y).ok_or(InjectorError::InvalidInput))
            .transpose()?;
        let mut entries = self.records.lock().unwrap();
        if entries.len() == self.capacity {
            entries.pop_front();
        }
        entries.push_back(RecordedInput {
            pixel,
            event: event.clone(),
        });
        Ok(())
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::MacOsCgEventInjector;
