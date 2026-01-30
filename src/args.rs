use std::path::PathBuf;
use clap::{Parser, ValueEnum};

#[derive(Debug, Default, ValueEnum, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServiceAction {
	#[default]
	None,
	Install,
	Uninstall,
	Start,
	Stop,
	Restart,
}

#[derive(Debug, Default, ValueEnum, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LevelFilter {
    Off,
    Error,
    Warn,
	#[default]
    Info,
    Debug,
    Trace,
}

impl LevelFilter {
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Off => "off",
			Self::Error => "error",
			Self::Warn => "warn",
			Self::Info => "info",
			Self::Debug => "debug",
			Self::Trace => "trace",
		}
	}
}

impl From<LevelFilter> for log::LevelFilter {
	fn from(value: LevelFilter) -> Self {
		match value {
			LevelFilter::Off => log::LevelFilter::Off,
			LevelFilter::Error => log::LevelFilter::Error,
			LevelFilter::Warn => log::LevelFilter::Warn,
			LevelFilter::Info => log::LevelFilter::Info,
			LevelFilter::Debug => log::LevelFilter::Debug,
			LevelFilter::Trace => log::LevelFilter::Trace,
		}
	}
}

#[derive(Debug, Parser)]
#[clap(author, version, about)]
pub struct Args {
	/// Config file path
	#[clap(long, short = 'c', default_value = "config.json")]
	pub config: PathBuf,

    /// Log level
    #[clap(long, short = 'l', default_value = "info")]
    pub loglevel: LevelFilter,

	/// Service action
	#[cfg(windows)]
	#[clap(long, default_value = "none")]
	pub service: ServiceAction,

	/// Service name
	#[cfg(windows)]
	#[clap(long)]
	pub service_name: Option<String>,
}
