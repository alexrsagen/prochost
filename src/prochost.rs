pub mod error;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use error::{ProchostError, Result};
use russh::{Channel, ChannelId, ChannelMsg};
use russh::keys::PublicKey;
use russh::server::{Auth, Handler, Msg, Session};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufWriter};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio::sync::Semaphore;
use tokio::time::{Instant, Interval};

use crate::cidr::Cidr;
use crate::config::Config;
use crate::pty::NativePtySystem;

async fn conditional_interval(interval: Option<&mut Interval>) -> Option<Instant> {
    match interval {
        Some(interval) => Some(interval.tick().await),
        None => None,
    }
}

#[derive(Debug, Clone)]
pub struct Prochost {
    config: Arc<Config>,
    ssh_config: Arc<russh::server::Config>,
    connections: Arc<Semaphore>,
    watchdog_interval: Option<Duration>,
}

impl Prochost {
    pub fn new(config: Arc<Config>, watchdog_interval: Option<Duration>) -> Result<Self> {
        let connections = Arc::new(Semaphore::new(config.server.max_connections));
        let ssh_config = Arc::new(config.server.ssh_config());
        Ok(Self {
            config,
            ssh_config,
            connections,
            watchdog_interval,
        })
    }

    pub async fn new_listen(config: Arc<Config>, shutdown: mpsc::Receiver<()>, watchdog_interval: Option<Duration>) -> Result<()> {
        let prochost = Self::new(config, watchdog_interval)?;
        prochost.listen(shutdown).await
    }

    pub async fn listen(self, mut shutdown: mpsc::Receiver<()>) -> Result<()> {
        // get configured port or fall back to default service port
        let Some(port) = self.config.server.listen.port() else {
            return Err(ProchostError::InvalidPort);
        };

        // get socketaddr (IP+port)
        let socket_addr = self.config.server.listen.random_socket_addr(port);
        if socket_addr.is_none() {
            return Err(ProchostError::InvalidHostname);
        }
        let socket_addr = socket_addr.unwrap();

        let listener = match TcpListener::bind(socket_addr).await {
            Ok(listener) => listener,
            Err(e) => return Err(ProchostError::BindError(e)),
        };

        log::info!("Listening for client connections on {}", &socket_addr);

        let (stdin_tx, mut stdin_rx) = mpsc::channel::<Vec<u8>>(self.config.process.input_buffer_size);
        let (stdout_tx, _stdout_rx) = broadcast::channel::<Vec<u8>>(self.config.process.output_buffer_size);
        let mut stdout_buf = vec![0; 256];
        let mut host_stdout = tokio::io::stdout();

        // start process
        log::info!("Starting process: {} {}", self.config.process.path.display(), self.config.process.arguments.join(" "));
        let mut last_start = Instant::now();
        let (mut master, mut child) = NativePtySystem::spawn(&mut self.config.process.command(), &Default::default()).await.map_err(ProchostError::ProcessSpawnError)?;

        // wait for startup and send initial input
        let stdin_tx_2 = stdin_tx.clone();
        let delay_before_startup_input = self.config.process.delay_before_startup_input.clone();
        let delay_between_startup_input = self.config.process.delay_between_startup_input.clone();
        let startup_input = self.config.process.startup_input.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay_before_startup_input).await;
            for input_str in startup_input {
                if let Err(e) = stdin_tx_2.send(input_str.into_bytes()).await {
                    log::warn!("Unable to send startup input: {e}");
                }
                tokio::time::sleep(delay_between_startup_input).await;
            }
        });

        let mut watchdog_interval = match self.watchdog_interval {
            Some(period) => Some(tokio::time::interval(period)),
            None => None,
        };

        // start main event loop
        'event_loop: loop {
            // check if process exited
            let exit_status = child.try_wait();
            match exit_status {
                Ok(Some(exit_status)) => {
                    // check if OK to restart process
                    let should_restart = if let Some(exit_code) = exit_status.code() {
                        if self.config.process.success_exit_codes.contains(&exit_code) {
                            log::info!("Process exited with code {exit_code} (success)");
                            self.config.process.restart_on_success
                        } else {
                            log::info!("Process exited with code {exit_code} (failure)");
                            self.config.process.restart_on_failure
                        }
                    } else {
                        log::error!("Process exited abnormally (failure)");
                        self.config.process.restart_on_failure
                    };

                    if !should_restart {
                        break 'event_loop;
                    }

                    let sleep_delay = self.config.process.restart_delay.saturating_sub(last_start.elapsed());
                    if !sleep_delay.is_zero() {
                        log::info!("Waiting {} second(s) before starting process", sleep_delay.as_secs());
                        tokio::time::sleep(sleep_delay).await;
                    }

                    // restart process
                    log::info!("Starting process: {} {}", self.config.process.path.display(), self.config.process.arguments.join(" "));
                    last_start = Instant::now();
                    (master, child) = NativePtySystem::spawn(&mut self.config.process.command(), &Default::default()).await.map_err(ProchostError::ProcessSpawnError)?;

                    // wait for startup and send initial input
                    let stdin_tx_2 = stdin_tx.clone();
                    let delay_before_startup_input = self.config.process.delay_before_startup_input.clone();
                    let delay_between_startup_input = self.config.process.delay_between_startup_input.clone();
                    let startup_input = self.config.process.startup_input.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(delay_before_startup_input).await;
                        for input_str in startup_input {
                            if let Err(e) = stdin_tx_2.send(input_str.into_bytes()).await {
                                log::warn!("Unable to send startup input: {e}");
                            }
                            tokio::time::sleep(delay_between_startup_input).await;
                        }
                    });

                    // clear stdin_rx
                    loop {
                        match stdin_rx.try_recv() {
                            Ok(_) => {}
                            Err(mpsc::error::TryRecvError::Empty) => break,
                            Err(e) => {
                                log::error!("Error while draining input channel: {e}");
                                break;
                            }
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    log::error!("Process exited with error: {e}");
                    break 'event_loop;
                }
            }

            // handle events
            tokio::select! {
                // listen for shutdown event
                shutdown = shutdown.recv() => {
                    match shutdown {
                        Some(()) => {
                            log::debug!("Received shutdown signal");
                            break 'event_loop;
                        }
                        None => {}
                    }
                }

                // wait for watchdog interval
                Some(_tick) = conditional_interval(watchdog_interval.as_mut()) => {
                    #[cfg(unix)]
                    {
                        match sd_notify::notify(false, &[sd_notify::NotifyState::Watchdog]) {
                            Ok(()) => {
                                log::debug!("Sent watchdog ping");
                            }
                            Err(e) => {
                                log::warn!("Unable to send watchdog ping: {e}");
                            }
                        }
                    }
                }

                // read from process, broadcast to clients
                stdout = master.read(&mut stdout_buf) => {
                    match stdout {
                        Ok(data_len) => {
                            host_stdout.write(&stdout_buf[..data_len]).await.map_err(ProchostError::OutputError)?;
                            stdout_tx.send(stdout_buf[..data_len].to_vec()).map_err(ProchostError::OutputBufferSendError)?;
                        }
                        Err(e) => {
                            log::warn!("Error reading data from process: {e}");
                        }
                    }
                }

                // read from clients, write to process
                stdin = stdin_rx.recv() => {
                    if let Some(data) = stdin {
                        // log::debug!("Writing data to process: {:?}", data);
                        if let Err(e) = master.write_all(&data).await {
                            log::warn!("Error writing data to process: {e}");
                        }
                        if let Err(e) = master.flush().await {
                            log::warn!("Error flushing process: {e}");
                        }
                    }
                }

                // accept new connections
                accept = listener.accept() => {
                    let (stream, addr) = match accept {
                        Ok(stream_addr) => stream_addr,
                        Err(e) => {
                            log::warn!("Could not accept client connection: {}", e);
                            continue 'event_loop;
                        }
                    };
                    tokio::task::spawn(self.clone().handle_client_connection(
                        stream,
                        addr,
                        stdin_tx.clone(),
                        stdout_tx.subscribe(),
                    ));
                }
            };
        }

        log::info!("Killing process and stopping process host");
        child.kill().map_err(ProchostError::ProcessKillError)?;
        Ok(())
    }

    async fn handle_client_connection(
        self,
        client: TcpStream,
        addr: SocketAddr,
        stdin_tx: mpsc::Sender<Vec<u8>>,
        stdout_rx: broadcast::Receiver<Vec<u8>>,
    ) {
        if let Ok(_guard) = self.connections.try_acquire() {
            // ensure client IP is allowed
            let connection_allowed = if self.config.server.allowed_networks_cidr.len() > 0 {
                let addr_cidr = Cidr::from_ipaddr(addr.ip());
                let mut addr_allowed = false;
                for cidr in &self.config.server.allowed_networks_cidr {
                    if cidr.contains(&addr_cidr) {
                        addr_allowed = true;
                        break;
                    }
                }
                addr_allowed
            } else {
                true
            };

            if connection_allowed {
                let max_connections = self.config.server.max_connections;
                let connections = max_connections - self.connections.available_permits();
                log::info!(
                    "Client {} connected ({}/{} connections)",
                    &addr,
                    connections,
                    max_connections
                );

                let handler = ProchostClient {
                    config: self.config.clone(),
                    client_addr: addr.clone(),
                    stdin_tx,
                    stdout_rx,
                    channels: HashMap::new(),
                };
                match russh::server::run_stream(self.ssh_config.clone(), client, handler).await {
                    Ok(session) => match session.await {
                        Ok(()) => {}
                        Err(ProchostError::SshError(russh::Error::IO(e))) => {
                            // ignore unexpected EOF, this means the client disconnected
                            if e.kind() != std::io::ErrorKind::UnexpectedEof {
                                log::info!("Client {} SSH session error: {} ({:?})", &addr, e, e);
                            }
                        }
                        Err(e) => {
                            log::info!("Client {} SSH session error: {} ({:?})", &addr, e, e);
                        }
                    }
                    Err(e) => {
                        log::info!("Client {} SSH connection error: {}", &addr, e);
                    }
                }

                log::info!("Client {} disconnected", &addr);
            } else {
                log::info!("Client {} connection refused: IP not allowed", &addr);
            }
        } else {
            log::info!("Too many open connections, disconnecting client {}", &addr);
        }
    }
}

#[derive(Debug)]
pub struct ProchostClient {
    config: Arc<Config>,
    client_addr: SocketAddr,
    stdin_tx: mpsc::Sender<Vec<u8>>,
    stdout_rx: broadcast::Receiver<Vec<u8>>,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl ProchostClient {
    async fn auth_publickey_internal(
        &mut self,
        username: &str,
        public_key: &PublicKey,
    ) -> Result<Auth> {
        let Some(user) = self
            .config
            .server
            .users
            .iter()
            .find(|user| user.username == username)
        else {
            log::info!("Client {} authentication failed: User not found", &self.client_addr);
            return Ok(Auth::reject());
        };
        if user.public_keys.iter().find(|user_pubkey| user_pubkey.0.key_data().eq(public_key.key_data())).is_some() {
            Ok(Auth::Accept)
        } else {
            Ok(Auth::reject())
        }
    }
}

impl Handler for ProchostClient {
    type Error = ProchostError;

    async fn auth_password(&mut self, username: &str, password: &str) -> Result<Auth> {
        log::info!("Client {} attempting password authentication with username {:?}", &self.client_addr, username);
        let Some(user) = self
            .config
            .server
            .users
            .iter()
            .find(|user| user.username == username)
        else {
            log::info!("Client {} authentication failed: User not found", &self.client_addr);
            return Ok(Auth::reject());
        };
        let Some(password_hash) = &user.password_hash else {
            log::info!("Client {} authentication failed: Password authentication is not supported for the user", &self.client_addr);
            return Ok(Auth::reject());
        };
        if matches!(bcrypt::verify(password, password_hash), Ok(true)) {
            Ok(Auth::Accept)
        } else {
            log::info!("Client {} authentication failed: Invalid password", &self.client_addr);
            Ok(Auth::reject())
        }
    }

    async fn auth_publickey_offered(
        &mut self,
        username: &str,
        public_key: &PublicKey,
    ) -> Result<Auth> {
        log::info!("Client {} offering public key authentication with username {:?} and fingerprint {}", &self.client_addr, username, public_key.fingerprint(Default::default()));

        self.auth_publickey_internal(username, public_key).await
    }

    async fn auth_publickey(
        &mut self,
        username: &str,
        public_key: &PublicKey,
    ) -> Result<Auth> {
        log::info!("Client {} attempting public key authentication with username {:?} and fingerprint {}", &self.client_addr, username, public_key.fingerprint(Default::default()));

        self.auth_publickey_internal(username, public_key).await
    }

    async fn auth_succeeded(
        &mut self,
        _session: &mut Session,
    ) -> Result<()> {
        log::info!("Client {} authentication successful", &self.client_addr);
        Ok(())
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        session: &mut Session,
    ) -> Result<bool> {
        let channel_id = channel.id();
        self.channels.insert(channel_id, channel);
        session.channel_success(channel_id)?;
        Ok(true)
    }

    async fn channel_eof(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<()> {
        session.close(channel)?;
        session.channel_success(channel)?;
        Ok(())
    }

    async fn channel_close(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<()> {
        self.channels.remove(&channel);
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<()> {
        session.channel_success(channel)?;

        if let Some(mut channel) = self.channels.remove(&channel) {
            let client_addr = self.client_addr.clone();
            let input = self.stdin_tx.clone();
            let mut stdout_rx = self.stdout_rx.resubscribe();
            tokio::spawn(async move {
                let mut ssh_stdout = BufWriter::new(channel.make_writer_ext(Some(0)));

                // start client event loop
                'event_loop: loop {
                    tokio::select! {
                        // check if channel gets closed
                        channel_msg = channel.wait() => {
                            match channel_msg {
                                Some(ChannelMsg::Data { data }) => {
                                    match input.send(data.to_vec()).await {
                                        Ok(()) => {}
                                        Err(e) => {
                                            log::warn!("Client {} failed to send message to input buffer channel: {}", client_addr, e);
                                        }
                                    }
                                }
                                Some(other) => {
                                    log::debug!("Client {} sent unhandled data message in channel ID {}: {:?}", client_addr, channel.id(), other);
                                }
                                None => {
                                    log::debug!("Client {} channel closed", client_addr);
                                    break 'event_loop;
                                }
                            }
                        }

                        // write STDOUT to client
                        stdout = stdout_rx.recv() => {
                            match stdout {
                                Ok(data) => {
                                    if let Err(e) = ssh_stdout.write_all(&data).await {
                                        log::warn!("Client {} STDOUT write error: {}", client_addr, e);
                                    }
                                    if let Err(e) = ssh_stdout.flush().await {
                                        log::warn!("Client {} STDOUT flush error: {}", client_addr, e);
                                    }
                                }
                                Err(broadcast::error::RecvError::Closed) => {
                                    break 'event_loop;
                                }
                                Err(e) => {
                                    log::debug!("Client {} STDOUT lag: {}", client_addr, e);
                                }
                            }
                        }
                    }
                }
            });
        }

        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<()> {
        session.channel_success(channel)?;
        Ok(())
    }
}
