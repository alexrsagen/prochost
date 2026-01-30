use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use tokio::process::Command;
use std::time::Duration;

use crate::cidr::Cidr;
use crate::hostport::HostPort;
use russh::keys::ssh_key::LineEnding;
use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKey};
use serde::{Deserialize, Serialize};

const DEFAULT_SSH_SERVER_ID: &'static str = concat!("SSH-2.0-", env!("CARGO_PKG_NAME"), "_", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerAuthenticationUser {
    pub username: String,
    pub password_hash: Option<String>,
    #[serde(default = "Vec::new")]
    pub public_keys: Vec<ConfigPublicKey>,
    #[serde(rename = "allowedNetworksCIDR", default = "Vec::new")]
    pub allowed_networks_cidr: Vec<Cidr>,
}

impl Default for ServerAuthenticationUser {
    fn default() -> Self {
        Self {
            username: String::from("admin"),
            password_hash: Some(String::from("admin")),
            public_keys: Vec::new(),
            allowed_networks_cidr: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ConfigPrivateKey(pub PrivateKey);

impl Serialize for ConfigPrivateKey {
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
		where
			S: serde::Serializer {
		serializer.serialize_str(&self.0.to_openssh(LineEnding::LF).map_err(serde::ser::Error::custom)?)
	}
}

impl<'de> Deserialize<'de> for ConfigPrivateKey {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
		where
			D: serde::Deserializer<'de> {
        let s = String::deserialize(deserializer)?;
        Ok(ConfigPrivateKey(PrivateKey::from_openssh(s.as_bytes()).map_err(serde::de::Error::custom)?))
	}
}

fn generate_host_keys() -> Vec<ConfigPrivateKey> {
    let mut rng = rand::thread_rng();
    let mut keys = Vec::new();
    if let Ok(ed25519_privkey) = PrivateKey::random(&mut rng, Algorithm::Ed25519) {
        keys.push(ConfigPrivateKey(ed25519_privkey));
    }
    if let Ok(rsa_privkey) = PrivateKey::random(
        &mut rng,
        Algorithm::Rsa {
            hash: Some(HashAlg::Sha256),
        },
    ) {
        keys.push(ConfigPrivateKey(rsa_privkey));
    }
    keys
}

#[derive(Debug, Clone)]
pub struct ConfigPublicKey(pub PublicKey);

impl Serialize for ConfigPublicKey {
	fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
		where
			S: serde::Serializer {
		serializer.serialize_str(&self.0.to_openssh().map_err(serde::ser::Error::custom)?)
	}
}

impl<'de> Deserialize<'de> for ConfigPublicKey {
	fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
		where
			D: serde::Deserializer<'de> {
        let s = String::deserialize(deserializer)?;
        Ok(ConfigPublicKey(PublicKey::from_openssh(&s).map_err(serde::de::Error::custom)?))
	}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ServerConfig {
    pub listen: HostPort,
    pub max_connections: usize,
    pub users: Vec<ServerAuthenticationUser>,
    #[serde(rename = "allowedNetworksCIDR", default = "Vec::new")]
    pub allowed_networks_cidr: Vec<Cidr>,
    #[serde(default = "generate_host_keys")]
    pub host_keys: Vec<ConfigPrivateKey>,
	pub server_id: String,
	pub auth_rejection_time: Duration,
    pub max_auth_attempts: usize,
    pub inactivity_timeout: Option<Duration>,
    pub keepalive_interval: Option<Duration>,
    pub keepalive_max: usize,
    pub nodelay: bool,
}

impl ServerConfig {
    pub fn ssh_config(&self) -> russh::server::Config {
        let mut keys = Vec::with_capacity(self.host_keys.len());
        for key in &self.host_keys {
            keys.push(key.0.clone());
        }

        let mut ssh_auth_methods = russh::MethodSet::empty();
        ssh_auth_methods.push(russh::MethodKind::Password);
        ssh_auth_methods.push(russh::MethodKind::PublicKey);
        russh::server::Config {
            server_id: russh::SshId::Standard(self.server_id.clone()),
            methods: ssh_auth_methods,
            auth_rejection_time: self.auth_rejection_time,
            auth_rejection_time_initial: None,
            keys,
            max_auth_attempts: self.max_auth_attempts,
            inactivity_timeout: self.inactivity_timeout,
            keepalive_interval: self.keepalive_interval,
            keepalive_max: self.keepalive_max,
            nodelay: self.nodelay,
            ..Default::default()
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen: HostPort::default(),
            max_connections: 1000,
            users: vec![ServerAuthenticationUser::default()],
            allowed_networks_cidr: Vec::from([Cidr::localhost_ipv4(), Cidr::localhost_ipv6()]),
            host_keys: generate_host_keys(),
			server_id: String::from(DEFAULT_SSH_SERVER_ID),
			auth_rejection_time: Duration::from_secs(1),
            max_auth_attempts: 10,
            inactivity_timeout: Some(Duration::from_secs(600)),
            keepalive_interval: None,
            keepalive_max: 3,
            nodelay: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProcessConfig {
    pub working_dir: Option<PathBuf>,
    pub path: PathBuf,
    pub arguments: Vec<String>,
    pub environment: Option<HashMap<String, String>>,
    pub inherit_environment: bool,
    pub success_exit_codes: Vec<i32>,
    pub restart_on_success: bool,
    pub restart_on_failure: bool,
    pub restart_delay: Duration,
    pub startup_input: Vec<String>,
    pub delay_before_startup_input: Duration,
    pub delay_between_startup_input: Duration,
    pub input_buffer_size: usize,
    pub output_buffer_size: usize,
}

impl ProcessConfig {
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.path);
        if let Some(working_dir) = &self.working_dir {
            command.current_dir(working_dir);
        }
        if !self.inherit_environment {
            command.env_clear();
        }
        if let Some(environment) = &self.environment {
            command.envs(environment);
        }
        command.args(&self.arguments);
        command.kill_on_drop(true);
        command.stdin(Stdio::piped());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        command
    }
}

impl Default for ProcessConfig {
    fn default() -> Self {
        let mut path = PathBuf::new();
        #[cfg(windows)]
        path.push("C:\\");
        #[cfg(unix)]
        path.push("/");
        path.push("path");
        path.push("to");
        path.push("executable");

        Self {
            working_dir: None,
            path,
            arguments: Vec::new(),
            environment: None,
            inherit_environment: false,
            success_exit_codes: vec![0],
            restart_on_success: true,
            restart_on_failure: false,
            restart_delay: Duration::from_secs(5),
            startup_input: Vec::new(),
            delay_before_startup_input:  Duration::from_secs(1),
            delay_between_startup_input:  Duration::from_millis(10),
            input_buffer_size: 100,
            output_buffer_size: 100,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct Config {
    pub server: ServerConfig,
    pub process: ProcessConfig,
}
