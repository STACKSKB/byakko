//! Native effect boundary. One worker owns the backend; the UI owns no HID I/O.
mod device;
mod executor;

pub use device::{Device, HostActivity, HostFrame};
pub use executor::{Executor, HostFailureStage, HostStats, Retirement};

pub mod audio_sample;
pub mod hid;
pub mod memory;
pub mod nia87;
pub mod notifications;
#[cfg(feature = "research-tools")]
pub mod research_fault;
#[cfg(feature = "research-tools")]
pub mod research_trace;
pub mod rongyuan;
pub mod screen_sample;
pub mod storage;
pub mod tester_input;
pub mod tester_usb;
