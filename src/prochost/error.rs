use core::fmt;

use tokio::sync::broadcast;

pub type Result<T> = core::result::Result<T, ProchostError>;

#[derive(Debug)]
pub enum ProchostError {
	InitAsyncRuntimeFailed(std::io::Error),
	InvalidPort,
	InvalidHostname,
	BindError(std::io::Error),
	ProcessSpawnError(crate::pty::PtyError),
	ProcessKillError(crate::pty::PtyError),
	SshError(russh::Error),
	OutputBufferSendError(broadcast::error::SendError<Vec<u8>>),
	OutputError(std::io::Error),
}

impl core::error::Error for ProchostError {}

impl fmt::Display for ProchostError {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::InitAsyncRuntimeFailed(e) => write!(f, "Could not initialize async runtime: {e}"),
			Self::InvalidPort => write!(f, "Invalid port number in configured server listen address"),
			Self::InvalidHostname => write!(f, "Could not resolve configured listen hostname"),
			Self::BindError(e) => write!(f, "Could not bind to configured listen address: {e}"),
			Self::ProcessSpawnError(e) => write!(f, "Error spawning process: {e}"),
			Self::ProcessKillError(e) => write!(f, "Error killing process: {e}"),
			Self::SshError(e) => write!(f, "{e}"),
			Self::OutputBufferSendError(e) => write!(f, "Error sending message to output buffer channel: {e}"),
			Self::OutputError(e) => write!(f, "Error outputting to STDOUT/STDERR: {e}"),
		}
	}
}

impl From<russh::Error> for ProchostError {
	fn from(e: russh::Error) -> Self {
		Self::SshError(e)
	}
}
