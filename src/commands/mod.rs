pub mod organize;

/// Process exit status of a command run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitStatus {
    Ok,
    /// The user declined the confirmation prompt or quit an interactive ask.
    Aborted,
    /// The run finished but some files failed to transfer.
    PartialErrors,
}

impl ExitStatus {
    pub fn code(self) -> i32 {
        match self {
            ExitStatus::Ok => 0,
            ExitStatus::Aborted => 2,
            ExitStatus::PartialErrors => 3,
        }
    }
}
