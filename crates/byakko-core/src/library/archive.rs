//! One retained diagnostic capture, independent of editable feature caches.
use crate::{
    model::archive::{ArchiveCapabilities, NativeArchive},
    validation::archive::{validate_capabilities, validate_format},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CaptureProblem {
    Capture(String),
    InvalidResult(String),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CaptureStatus {
    Empty,
    Ready,
    Failed(CaptureProblem),
}
pub struct Capture {
    capabilities: ArchiveCapabilities,
    captured: Option<NativeArchive>,
    status: CaptureStatus,
}
impl Capture {
    pub fn new(capabilities: ArchiveCapabilities) -> Result<Self, String> {
        validate_capabilities(&capabilities)?;
        Ok(Self {
            capabilities,
            captured: None,
            status: CaptureStatus::Empty,
        })
    }
    pub fn capabilities(&self) -> &ArchiveCapabilities {
        &self.capabilities
    }
    /// Last successful capture; consult status to distinguish a failed newer attempt.
    pub fn captured(&self) -> Option<&NativeArchive> {
        self.captured.as_ref()
    }
    pub fn status(&self) -> &CaptureStatus {
        &self.status
    }
    pub(crate) fn accept(
        &mut self,
        result: Result<NativeArchive, String>,
    ) -> Result<(), CaptureProblem> {
        self.accept_capture(result, false)
    }
    pub(crate) fn accept_reset(&mut self, archive: NativeArchive) -> Result<(), CaptureProblem> {
        self.accept_capture(Ok(archive), true)
    }
    fn accept_capture(
        &mut self,
        result: Result<NativeArchive, String>,
        reset: bool,
    ) -> Result<(), CaptureProblem> {
        let result = result.map_err(CaptureProblem::Capture).and_then(|archive| {
            let format_id = if reset {
                self.capabilities
                    .reset_format_id
                    .as_deref()
                    .ok_or_else(|| CaptureProblem::InvalidResult("No reset backup format".into()))?
            } else {
                &self.capabilities.format_id
            };
            validate_format(&self.capabilities, format_id, &archive)
                .map_err(CaptureProblem::InvalidResult)?;
            Ok(archive)
        });
        match result {
            Ok(archive) => {
                self.captured = Some(archive);
                self.status = CaptureStatus::Ready;
                Ok(())
            }
            Err(problem) => {
                self.status = CaptureStatus::Failed(problem.clone());
                Err(problem)
            }
        }
    }
}
