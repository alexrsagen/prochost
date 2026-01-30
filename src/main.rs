mod alloc;
mod args;
mod bytesize;
mod cidr;
mod config;
mod hostport;
mod logger;
mod prochost;
mod pty;

use clap::Parser;
use std::fs::{File, OpenOptions};
use std::io::Seek;
use std::sync::Arc;
use std::ffi::OsString;
use std::time::Duration;
use tokio::sync::mpsc;

use prochost::Prochost;
use prochost::error::ProchostError;

use std::process::exit;

#[cfg(windows)]
use std::process::abort;

#[cfg(windows)]
use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
        ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

#[cfg(windows)]
use windows_sys::Win32::Foundation::ERROR_FAILED_SERVICE_CONTROLLER_CONNECT;

use crate::config::Config;

#[global_allocator]
static GLOBAL: alloc::SystemTrackingAllocator = alloc::SystemTrackingAllocator::new_system();

#[cfg(unix)]
fn main() {
    let args = init_args(std::env::args_os().collect());
    init_logger(&args);

    #[cfg(target_os = "linux")]
    let _ = sd_notify::notify(false, &[sd_notify::NotifyState::Ready]);
    let mut watchdog_usec = 0;
    let _ = sd_notify::watchdog_enabled(false, &mut watchdog_usec);
    let watchdog_interval = if watchdog_usec != 0 {
        Some(Duration::from_micros(watchdog_usec))
    } else {
        None
    };

    match run_prochost(&args, watchdog_interval) {
        Ok(()) => {
            #[cfg(target_os = "linux")]
            let _ = sd_notify::notify(false, &[sd_notify::NotifyState::Stopping]);
        }

        Err(e) => {
            log::error!("{}", e);

            #[cfg(target_os = "linux")]
            let _ = sd_notify::notify(false, &[sd_notify::NotifyState::Errno(1)]);

            exit(1);
        }
    };

    exit(0);
}

/// Waits for a signal that requests a graceful shutdown, like SIGTERM or SIGINT.
#[cfg(unix)]
async fn wait_for_signal() {
    use tokio::signal::unix::{signal, SignalKind};

    // Infos here:
    // https://www.gnu.org/software/libc/manual/html_node/Termination-Signals.html
    let mut signal_terminate = signal(SignalKind::terminate()).unwrap();
    let mut signal_interrupt = signal(SignalKind::interrupt()).unwrap();

    tokio::select! {
        _ = signal_terminate.recv() => log::debug!("Received SIGTERM."),
        _ = signal_interrupt.recv() => log::debug!("Received SIGINT."),
    };
}

/// Waits for a signal that requests a graceful shutdown, Ctrl-C (SIGINT).
#[cfg(windows)]
async fn wait_for_signal() {
    use tokio::signal::windows;

    // Infos here:
    // https://learn.microsoft.com/en-us/windows/console/handlerroutine
    let mut signal_c = windows::ctrl_c().unwrap();
    let mut signal_break = windows::ctrl_break().unwrap();
    let mut signal_close = windows::ctrl_close().unwrap();
    let mut signal_shutdown = windows::ctrl_shutdown().unwrap();

    tokio::select! {
        _ = signal_c.recv() => log::debug!("Received CTRL_C."),
        _ = signal_break.recv() => log::debug!("Received CTRL_BREAK."),
        _ = signal_close.recv() => log::debug!("Received CTRL_CLOSE."),
        _ = signal_shutdown.recv() => log::debug!("Received CTRL_SHUTDOWN."),
    };
}

fn run_prochost(args: &args::Args, watchdog_interval: Option<Duration>) -> Result<(), ProchostError> {
    let config = init_config(&args);
    log::info!("Initializing async runtime...");
    let rt = tokio::runtime::Runtime::new().map_err(|e| ProchostError::InitAsyncRuntimeFailed(e))?;
    let (shutdown_tx, shutdown_rx) = mpsc::channel(1);
    rt.spawn(async move {
        wait_for_signal().await;
        if let Err(e) = shutdown_tx.send(()).await {
            log::error!("Unable to send shutdown signal: {e}");
        }
    });
    rt.block_on(Prochost::new_listen(config, shutdown_rx, watchdog_interval))
}

#[cfg(windows)]
const SERVICE_NAME: &'static str = env!("CARGO_PKG_NAME");

#[cfg(windows)]
const SERVICE_DISPLAY_NAME: &'static str = "ProcessHost";

#[cfg(windows)]
const SERVICE_DESCRIPTION: &'static str = env!("CARGO_PKG_DESCRIPTION");

#[cfg(windows)]
fn service_main(arguments: Vec<OsString>) {
    // Create async runtime
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => Arc::new(rt),
        Err(e) => {
            log::error!("Unable to initialize async runtime: {}", e);
            abort();
        }
    };

    // Parse args from environment, as service arguments usually only contain the service name
    let args = init_args(std::env::args_os().collect());
    let config = init_config(&args);

    // Get service name from the first argument, falling back to explicitly provided service name in arguments or constant/well-known service name
    let default_service_name = args
        .service_name
        .as_ref()
        .map(|s| s.as_str())
        .unwrap_or(SERVICE_NAME);
    let service_name = arguments
        .first()
        .map(|s| s.to_str().unwrap_or(&default_service_name))
        .unwrap_or(default_service_name);

    let (shutdown_tx, shutdown_rx) = mpsc::channel(1);

    // Create Windows service event handler
    let rt_cloned = rt.clone();
    let event_handler = move |control_event| -> ServiceControlHandlerResult {
        match control_event {
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            ServiceControl::Stop | ServiceControl::Shutdown => {
                log::debug!("Received shutdown service control event, dispatching shutdown signal");
                match rt_cloned.block_on(shutdown_tx.send(())) {
                    Ok(()) => {}
                    Err(e) => {
                        log::warn!("Unable to dispatch service shutdown signal: {}", e);
                    }
                };
                ServiceControlHandlerResult::NoError
            }
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };

    // Register Windows service event handler
    let status_handle = match service_control_handler::register(service_name, event_handler) {
        Ok(status_handle) => status_handle,
        Err(e) => {
            log::error!("Could not register service control handler: {}", e);
            abort();
        }
    };

    // Tell the system that the service is running now
    let status_res = status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        exit_code: ServiceExitCode::NO_ERROR,
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    });
    if let Err(e) = status_res {
        log::warn!("Unable to update service status: {}", e);
    }

    let exit_code = match rt.block_on(Prochost::new_listen(config, shutdown_rx, None)) {
        Ok(()) => ServiceExitCode::NO_ERROR,
        Err(e) => {
            log::error!("{}", e);
            ServiceExitCode::Win32(1)
        }
    };

    // Tell the system that the service is stopped now
    let status_res = status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code,
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    });
    if let Err(e) = status_res {
        log::warn!("Unable to update service status: {}", e);
    }
}

#[cfg(windows)]
define_windows_service!(ffi_service_main, service_main);

#[cfg(windows)]
fn main() -> windows_service::Result<()> {
    let args = init_args(std::env::args_os().collect());
    init_logger(&args);
    let service_name = OsString::from(args.service_name.as_deref().unwrap_or(SERVICE_NAME));

    match args.service {
        args::ServiceAction::None => {
            match service_dispatcher::start(service_name, ffi_service_main) {
                Ok(()) => {}
                Err(e) => {
                    if let windows_service::Error::Winapi(e) = &e {
                        if let Some(errno) = e.raw_os_error() {
                            if errno as u32 == ERROR_FAILED_SERVICE_CONTROLLER_CONNECT {
                                // Not running as service, start normally
                                return match run_prochost(&args, None) {
                                    Ok(()) => Ok(()),
                                    Err(e) => {
                                        log::error!("{}", e);
                                        exit(1);
                                    }
                                };
                            }
                        }
                    }
                    log::error!("Unable to start service control dispatcher: {}", &e);
                }
            }
        }

        args::ServiceAction::Install => {
            let manager_access =
                ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE;
            let service_manager = ServiceManager::local_computer(None::<&str>, manager_access)?;
            let service_binary_path = std::env::current_exe().unwrap();
            let service_info = ServiceInfo {
                name: service_name.clone(),
                display_name: OsString::from(SERVICE_DISPLAY_NAME),
                service_type: ServiceType::OWN_PROCESS,
                start_type: ServiceStartType::AutoStart,
                error_control: ServiceErrorControl::Normal,
                executable_path: service_binary_path,
                launch_arguments: vec![
                    OsString::from("-c"),
                    OsString::from(args.config),
                    OsString::from("-l"),
                    OsString::from(args.loglevel.as_str()),
                    OsString::from("--service-name"),
                    service_name,
                ],
                dependencies: vec![],
                account_name: None,
                account_password: None,
            };
            let service = service_manager.create_service(
                &service_info,
                ServiceAccess::CHANGE_CONFIG | ServiceAccess::START,
            )?;
            service.set_description(SERVICE_DESCRIPTION)?;
            let failure_actions = ServiceFailureActions {
                reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)),
                reboot_msg: None,
                command: None,
                actions: Some(vec![ServiceAction {
                    action_type: ServiceActionType::Restart,
                    delay: Duration::from_secs(5),
                }]),
            };
            service.update_failure_actions(failure_actions)?;
            log::info!("Service installed.");
            let start_args: &[OsString] = &[];
            service.start(start_args)?;
            log::info!("Service started.");
        }

        args::ServiceAction::Uninstall => {
            let manager_access = ServiceManagerAccess::CONNECT;
            let service_manager = ServiceManager::local_computer(None::<&str>, manager_access)?;
            let service = service_manager.open_service(
                &service_name,
                ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE,
            )?;
            loop {
                let service_status = service.query_status()?;
                if service_status.current_state == ServiceState::Stopped {
                    break;
                }
                if service_status.current_state != ServiceState::StopPending {
                    service.stop()?;
                }
                log::info!("Waiting for service to stop...");
                std::thread::sleep(Duration::from_secs(5));
            }
            log::info!("Service stopped.");
            service.delete()?;
            log::info!("Service uninstalled.");
        }

        args::ServiceAction::Start => {
            let manager_access = ServiceManagerAccess::CONNECT;
            let service_manager = ServiceManager::local_computer(None::<&str>, manager_access)?;
            let service = service_manager.open_service(&service_name, ServiceAccess::START)?;
            let start_args: &[OsString] = &[];
            service.start(start_args)?;
            log::info!("Service started.");
        }

        args::ServiceAction::Stop => {
            let manager_access = ServiceManagerAccess::CONNECT;
            let service_manager = ServiceManager::local_computer(None::<&str>, manager_access)?;
            let service = service_manager.open_service(
                &service_name,
                ServiceAccess::QUERY_STATUS | ServiceAccess::STOP,
            )?;
            loop {
                let service_status = service.query_status()?;
                if service_status.current_state == ServiceState::Stopped {
                    break;
                }
                if service_status.current_state != ServiceState::StopPending {
                    service.stop()?;
                }
                log::info!("Waiting for service to stop...");
                std::thread::sleep(Duration::from_secs(5));
            }
            log::info!("Service stopped.");
        }

        args::ServiceAction::Restart => {
            let manager_access = ServiceManagerAccess::CONNECT;
            let service_manager = ServiceManager::local_computer(None::<&str>, manager_access)?;
            let service = service_manager.open_service(
                &service_name,
                ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::START,
            )?;
            loop {
                let service_status = service.query_status()?;
                if service_status.current_state == ServiceState::Stopped {
                    break;
                }
                if service_status.current_state != ServiceState::StopPending {
                    service.stop()?;
                }
                log::info!("Waiting for service to stop...");
                std::thread::sleep(Duration::from_secs(5));
            }
            log::info!("Service stopped.");
            let start_args: &[OsString] = &[];
            service.start(start_args)?;
            log::info!("Service started.");
        }
    }

    Ok(())
}

fn init_args(arguments: Vec<OsString>) -> args::Args {
    args::Args::parse_from(arguments)
}

fn init_logger(args: &args::Args) {
    match logger::try_init(args.loglevel.into()) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("Unable to set up logging: {}", e);
            exit(1);
        }
    }
}

fn init_config(args: &args::Args) -> Arc<Config> {
    log::info!("Loading configuration...");
    // load config
    let (mut config_file, mut config) = match OpenOptions::new().read(true).write(true).open(&args.config) {
        // load config from existing file
        Ok(mut config_file) => match serde_json::from_reader::<&mut File, Config>(&mut config_file) {
            Ok(config) => (config_file, config),
            Err(e) => {
                log::error!(
                    "Unable to read config file {}: {}",
                    args.config.display(),
                    e
                );
                exit(1);
            }
        }

        // create default config if no config exists
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::error!(
                    "Unable to open config file {} for reading: {}",
                    args.config.display(),
                    e
                );
                exit(1);
            }

            let default_config = config::Config::default();

            // create default config file
            let mut config_file = match File::create(&args.config) {
                Ok(config_file) => config_file,
                Err(e) => {
                    log::error!(
                        "Unable to open config file {} for writing: {}",
                        args.config.display(),
                        e
                    );
                    exit(1);
                }
            };
            match serde_json::to_writer_pretty(&mut config_file, &default_config) {
                Ok(()) => {
                    log::info!(
                        "Wrote default config file to {}",
                        args.config.display()
                    );
                }
                Err(e) => {
                    log::warn!(
                        "Unable to write default config file to {}: {}",
                        args.config.display(),
                        e
                    );
                }
            };

            (config_file, default_config)
        }
    };

    // hash any unhashed passwords
    let mut modified = false;
    let bcrypt_regex = regex::Regex::new("^[$]2[abxy]?[$](?:0[4-9]|[12][0-9]|3[01])[$][./0-9a-zA-Z]{53}$").unwrap();
    for user in &mut config.server.users {
        let Some(password_hash) = &user.password_hash else {
            continue;
        };
        if !bcrypt_regex.is_match_at(password_hash, 0) {
            match bcrypt::hash(password_hash, bcrypt::DEFAULT_COST) {
                Ok(new_hash) => {
                    user.password_hash = Some(new_hash);
                    modified = true;
                }
                Err(e) => {
                    log::error!(
                        "Unable to hash password of user {}: {}",
                        user.username,
                        e
                    );
                    exit(1);
                }
            }
        }
    }

    if modified {
        match config_file.seek(std::io::SeekFrom::Start(0)) {
            Ok(_old_offset) => {
                match serde_json::to_writer_pretty(&mut config_file, &config) {
                    Ok(()) => {
                        log::info!(
                            "Wrote updated config file to {}",
                            args.config.display()
                        );
                    }
                    Err(e) => {
                        log::warn!(
                            "Unable to write updated config file to {}: {}",
                            args.config.display(),
                            e
                        );
                    }
                }
            }
            Err(e) => {
                log::warn!(
                    "Unable to write updated config file to {}: {}",
                    args.config.display(),
                    e
                );
            }
        }
    }

    Arc::new(config)
}
