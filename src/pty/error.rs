//! Error types for the rust-pty crate.
//!
//! This module provides a unified error type [`PtyError`] that covers all
//! possible failure modes when working with pseudo-terminals.

use core::fmt;
use std::io;

/// A specialized Result type for PTY operations.
pub type Result<T> = std::result::Result<T, PtyError>;

/// The error type for PTY operations.
///
/// This enum represents all possible errors that can occur when creating,
/// using, or managing pseudo-terminals across different platforms.
#[derive(Debug)]
pub enum PtyError {
    /// Failed to create a new PTY.
    Create(io::Error),

    /// Failed to clone a ConPTY handle.
    #[cfg(windows)]
    CloneConPtyHandle(io::Error),

    /// Failed to spawn a child process.
    Spawn(io::Error),

    /// Failed to initialize process/thread creation attribute list.
    #[cfg(windows)]
    InitializeProcThreadAttributeList(io::Error),

    /// Failed to update process/thread creation attribute.
    #[cfg(windows)]
    UpdateProcThreadAttribute(io::Error),

    /// An I/O error occurred during PTY operations.
    Io(io::Error),

    /// Failed to set terminal attributes.
    SetAttributes(io::Error),

    /// Failed to get terminal attributes.
    GetAttributes(io::Error),

    /// Failed to resize the PTY.
    Resize(io::Error),

    /// The PTY has been closed.
    Closed,

    /// The child process has exited.
    ProcessExited(i32),

    /// The child process was killed by a signal.
    #[cfg(unix)]
    ProcessSignaled(i32),

    /// Failed to send a signal to the child process.
    Signal(io::Error),

    /// Failed to wait for the child process.
    Wait(io::Error),

    /// Invalid window size specified.
    InvalidWindowSize {
        /// The requested width.
        width: u16,
        /// The requested height.
        height: u16,
    },

    /// The operation timed out.
    Timeout,

    /// Platform-specific error on Unix.
    #[cfg(unix)]
    Unix {
        /// Description of the error.
        message: String,
        /// The underlying errno value.
        errno: i32,
    },

    /// Platform-specific error on Windows.
    #[cfg(windows)]
    Windows {
        /// Description of the error.
        message: String,
        /// The Windows error code.
        code: u32,
    },

    /// ConPTY is not available (Windows version too old).
    #[cfg(windows)]
    ConPtyNotAvailable,
}

impl std::error::Error for PtyError {}

impl fmt::Display for PtyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create(e) => write!(f, "failed to create PTY: {e}"),
            #[cfg(windows)]
            Self::CloneConPtyHandle(e) => write!(f, "failed to clone a ConPTY handle: {e}"),
            Self::Spawn(e) => write!(f, "failed to spawn process: {e}"),
            #[cfg(windows)]
            Self::InitializeProcThreadAttributeList(e) => write!(f, "failed to initialize process/thread creation attribute list: {e}"),
            #[cfg(windows)]
            Self::UpdateProcThreadAttribute(e) => write!(f, "failed to update process/thread creation attribute: {e}"),
            Self::Io(e) => write!(f, "PTY I/O error: {e}"),
            Self::SetAttributes(e) => write!(f, "failed to set terminal attributes: {e}"),
            Self::GetAttributes(e) => write!(f, "failed to get terminal attributes: {e}"),
            Self::Resize(e) => write!(f, "failed to resize PTY: {e}"),
            Self::Closed => write!(f, "PTY has been closed"),
            Self::ProcessExited(status) => write!(f, "child process exited with status: {status}"),
            #[cfg(unix)]
            Self::ProcessSignaled(signal) => write!(f, "child process killed by signal: {signal}"),
            Self::Signal(e) => write!(f, "failed to send signal: {e}"),
            Self::Wait(e) => write!(f, "failed to wait for child: {e}"),
            Self::InvalidWindowSize { width, height } => write!(f, "invalid window size: {width}x{height}"),
            Self::Timeout => write!(f, "operation timed out"),
            #[cfg(unix)]
            Self::Unix { message, errno } => write!(f, "Unix error: {message}"),
            #[cfg(windows)]
            Self::Windows { message, code } => write!(f, "Windows error: {message} (code: {code})"),
            #[cfg(windows)]
            Self::ConPtyNotAvailable => write!(f, "ConPTY is not available on this Windows version"),
        }
    }
}

impl From<io::Error> for PtyError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[cfg(unix)]
impl From<rustix::io::Errno> for PtyError {
    fn from(errno: rustix::io::Errno) -> Self {
        Self::Io(io::Error::from_raw_os_error(errno.raw_os_error()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_display() {
        let err = PtyError::Closed;
        assert_eq!(err.to_string(), "PTY has been closed");
    }

    #[test]
    fn error_from_io() {
        let io_err = io::Error::new(io::ErrorKind::NotFound, "not found");
        let pty_err: PtyError = io_err.into();
        assert!(matches!(pty_err, PtyError::Io(_)));
    }
}
