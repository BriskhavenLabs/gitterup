//! A single paired computer initiates a mutually authenticated TLS connection.
//! This port accepts only worker replies. It never serves dashboard requests.
pub(crate) mod pairing;
use crate::machine;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    io::{IsTerminal, Write},
    net::SocketAddrV4,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    time::{sleep, timeout},
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        ClientConfig, RootCertStore, ServerConfig,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer},
        server::WebPkiClientVerifier,
    },
};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
struct Identity {
    id: Uuid,
    name: String,
    address: SocketAddrV4,
    certificate: Vec<u8>,
    private: Vec<u8>,
    peer: Vec<u8>,
}
impl Identity {
    fn roots(&self) -> Result<RootCertStore> {
        let mut roots = RootCertStore::empty();
        roots.add(CertificateDer::from(self.peer.clone()))?;
        Ok(roots)
    }
    fn server(&self) -> Result<TlsAcceptor> {
        let verifier = WebPkiClientVerifier::builder_with_provider(
            Arc::new(self.roots()?),
            Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider()),
        )
        .build()?;
        let cfg = ServerConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_client_cert_verifier(verifier)
        .with_single_cert(
            vec![self.certificate.clone().into()],
            PrivatePkcs8KeyDer::from(self.private.clone()).into(),
        )?;
        Ok(Arc::new(cfg).into())
    }
    fn client(&self) -> Result<TlsConnector> {
        validate(self.address)?;
        let cfg = ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(self.roots()?)
        .with_client_auth_cert(
            vec![self.certificate.clone().into()],
            PrivatePkcs8KeyDer::from(self.private.clone()).into(),
        )?;
        Ok(Arc::new(cfg).into())
    }
}
fn validate(address: SocketAddrV4) -> Result<()> {
    ensure!(
        (address.ip().is_private()
            || address.ip().is_loopback()
            || matches!(address.ip().octets(), [100, 64..=127, _, _]))
            && address.port() > 1023,
        "Choose a local network address and a port above 1023"
    );
    Ok(())
}
fn pair(address: SocketAddrV4, name: String) -> Result<(Identity, Identity)> {
    validate(address)?;
    ensure!(
        !name.trim().is_empty() && name.len() <= 48 && !name.chars().any(char::is_control),
        "Choose a short computer name"
    );
    let manager = rcgen::generate_simple_self_signed(vec!["manager.invalid".into()])?;
    let worker = rcgen::generate_simple_self_signed(vec!["worker.invalid".into()])?;
    let id = Uuid::new_v4();
    let make = |own: &rcgen::CertifiedKey<rcgen::KeyPair>,
                peer: &rcgen::CertifiedKey<rcgen::KeyPair>| Identity {
        id,
        address,
        name: name.clone(),
        certificate: own.cert.der().to_vec(),
        private: own.signing_key.serialize_der(),
        peer: peer.cert.der().to_vec(),
    };
    Ok((make(&manager, &worker), make(&worker, &manager)))
}
fn create(path: &Path, data: &[u8]) -> Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}
/// Save a manager identity in root and send the matching worker identity to a trusted pipe.
/// Refuse terminal output, invalid addresses and any existing pairing.
pub(crate) fn invite(root: &Path, address: SocketAddrV4, name: String) -> Result<()> {
    ensure!(
        !std::io::stdout().is_terminal(),
        "Use a trusted private pipe to the other computer"
    );
    let (server, client) = pair(address, name)?;
    create(
        &root.join("manager-link.json"),
        &serde_json::to_vec(&server)?,
    )?;
    std::io::stdout().write_all(&serde_json::to_vec(&client)?)?;
    Ok(())
}
/// Import a worker identity from a trusted pipe into root. Reject invalid or existing credentials.
pub(crate) async fn join(root: &Path) -> Result<()> {
    let mut bytes = vec![];
    timeout(
        Duration::from_secs(30),
        tokio::io::stdin().take(32768).read_to_end(&mut bytes),
    )
    .await??;
    let identity: Identity = serde_json::from_slice(&bytes)?;
    identity.client()?;
    create(
        &root.join("worker-link.json"),
        &serde_json::to_vec(&identity)?,
    )
}

/// Live display summary of the job currently assigned to a paired worker.
/// Carries only non-secret display metadata (repository, title, stage, start time).
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Debug)]
pub(crate) struct WorkerActivity {
    pub(crate) project: String,
    pub(crate) title: String,
    pub(crate) stage: String,
    pub(crate) started_at: u64,
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Command {
    Ping,
    Prepare(String),
    PrepareX64(String),
    PrepareWindowsX64(String),
    PrepareMacosArm64(String),
    Start(String, String),
    Dispose(String),
    Activity(Option<WorkerActivity>),
}
#[derive(Serialize, Deserialize, PartialEq)]
enum Reply {
    Capacity(Capacity),
    Ok,
    Failed,
}
async fn send<T: Serialize>(stream: &mut (impl AsyncWrite + Unpin), msg: &T) -> Result<()> {
    let bytes = serde_json::to_vec(msg)?;
    ensure!(bytes.len() <= 300000, "Message too large");
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await?;
    Ok(())
}
async fn receive<T: DeserializeOwned>(stream: &mut (impl AsyncRead + Unpin)) -> Result<T> {
    let size = stream.read_u32().await? as usize;
    ensure!(size <= 300000, "Message too large");
    let mut bytes = vec![0; size];
    stream.read_exact(&mut bytes).await?;
    Ok(serde_json::from_slice(&bytes)?)
}

/// Guest operating system provided by a worker or requested by a GitHub job.
/// Older workers and saved jobs were exclusively Linux.
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy, Debug, Default)]
pub(crate) enum GuestOs {
    #[default]
    Linux,
    Windows,
    #[serde(rename = "macOS", alias = "Macos", alias = "macos")]
    Macos,
}
impl GuestOs {
    /// Return the primary guest operating system built into this binary without I/O.
    pub(crate) fn native() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }

    /// Return the GitHub Actions self-hosted runner OS label (`Linux`, `Windows`, or `macOS`).
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Linux => "Linux",
            Self::Windows => "Windows",
            Self::Macos => "macOS",
        }
    }

    /// Encode a guest prepare command for the worker's OS and processor architecture.
    /// Fails if an unsupported OS/architecture pair is requested.
    pub(crate) fn prepare(self, arch: Architecture, name: String) -> Result<Command> {
        match (self, arch) {
            (Self::Linux, Architecture::Arm64) => Ok(Command::Prepare(name)),
            (Self::Linux, Architecture::X64) => Ok(Command::PrepareX64(name)),
            (Self::Windows, Architecture::X64) => Ok(Command::PrepareWindowsX64(name)),
            (Self::Macos, Architecture::Arm64) => Ok(Command::PrepareMacosArm64(name)),
            (Self::Windows, Architecture::Arm64) => {
                anyhow::bail!("Windows ARM64 workers are not supported yet.")
            }
            (Self::Macos, Architecture::X64) => {
                anyhow::bail!("macOS x64 workers are not supported.")
            }
        }
    }
}

// Older workers and saved jobs were exclusively ARM64.
#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy, Debug, Default)]
pub(crate) enum Architecture {
    #[default]
    #[serde(rename = "ARM64")]
    Arm64,
    X64,
}
impl Architecture {
    /// Return the build target without probing the host or performing fallible I/O.
    pub(crate) fn native() -> Self {
        if cfg!(target_arch = "x86_64") {
            Self::X64
        } else {
            Self::Arm64
        }
    }

    /// Encode a guest name for a Linux worker. Legacy messages mean ARM64.
    /// Infallible. The worker checks its own OS and architecture before creating a guest.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn prepare(self, name: String) -> Command {
        match self {
            Self::Arm64 => Command::Prepare(name),
            Self::X64 => Command::PrepareX64(name),
        }
    }
}

#[derive(Serialize, Deserialize, PartialEq, Clone)]
pub(crate) struct Capacity {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    build: Option<crate::software::Build>,
    #[serde(default)]
    pub(crate) os: GuestOs,
    /// All guest operating systems currently prepared on this host (e.g. `[Linux, macOS]`).
    /// Empty on older workers, which implicitly support `[self.os]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) supported_os: Vec<GuestOs>,
    #[serde(default)]
    pub(crate) arch: Architecture,
    #[serde(default)]
    pub(crate) activity_supported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stopped_guest: Option<String>,
    cores: usize,
    free_gib: u64,
    busy: bool,
}
impl Capacity {
    /// Return a fixed queue warning for insufficient resources. Busy machines
    /// may recover space during cleanup, so defer their warning. No I/O or errors.
    pub(crate) fn queue_warning(&self) -> Option<&'static str> {
        if self.busy {
            None
        } else if self.free_gib < crate::machine::RUN_GIB {
            Some("Waiting for 15 GiB free on the build drive")
        } else if self.cores < 4 {
            Some("Waiting for a computer with four processor cores")
        } else {
            None
        }
    }

    /// Check the last report against the minimum host requirements. No I/O or errors.
    pub(crate) fn available(&self) -> bool {
        self.require_available().is_ok()
    }

    /// Check this host report before starting a manual run. Return success
    /// for a usable report or explain the first resource that needs attention.
    pub(crate) fn require_available(&self) -> Result<()> {
        ensure!(
            !self.busy,
            "This computer is busy. Queue the check or choose another computer."
        );
        ensure!(
            self.free_gib >= crate::machine::RUN_GIB,
            "This computer reports {} GiB free. Free at least 15 GiB on the build drive.",
            self.free_gib
        );
        ensure!(
            self.cores >= 4,
            "This computer needs four processor cores. Choose another computer."
        );
        Ok(())
    }

    // Keep reporting an exited listener until disposal. Exit alone says nothing
    // about the outcome, which only GitHub can confirm. Log a brief secret-free
    // diagnostic line once if the listener exits with a non-zero status.
    fn heartbeat(
        active: Option<&str>,
        child: Option<&mut tokio::process::Child>,
        logged_exit: &mut bool,
    ) -> Result<Self> {
        let mut info = Self::current(active.is_some());
        if let Some(child) = child
            && let Some(status) = child.try_wait()?
        {
            if !*logged_exit {
                *logged_exit = true;
                if !status.success()
                    && let Some(guest) = active
                {
                    eprintln!("Listener exited for guest {guest} with status {status}");
                }
            }
            info.stopped_guest = active.map(String::from);
        }
        Ok(info)
    }

    /// Return all guest operating systems supported by this host. Older workers
    /// without `supported_os` fall back to `[self.os]`. No I/O or errors.
    pub(crate) fn supported_oses(&self) -> Vec<GuestOs> {
        if self.supported_os.is_empty() {
            vec![self.os]
        } else {
            self.supported_os.clone()
        }
    }

    /// Return true when this host can run disposable guests for `os`. No I/O or errors.
    pub(crate) fn supports_os(&self, os: GuestOs) -> bool {
        if self.supported_os.is_empty() {
            self.os == os
        } else {
            self.supported_os.contains(&os)
        }
    }

    /// Check whether this host's guest OS capabilities and processor architecture
    /// satisfy a job's request. Returns false if the guest OS is unsupported or
    /// an explicitly requested architecture differs.
    pub(crate) fn matches(&self, os: GuestOs, arch: Option<Architecture>) -> bool {
        self.supports_os(os) && arch.is_none_or(|wanted| self.arch == wanted)
    }

    /// Report capacity for the current host and its supplied busy state.
    /// An unavailable measurement reports zero, preventing automatic placement.
    pub(crate) fn current(busy: bool) -> Self {
        let os = GuestOs::native();
        let mut supported_os = vec![os];
        if crate::machine::has_macos_base_fast() && !supported_os.contains(&GuestOs::Macos) {
            supported_os.push(GuestOs::Macos);
        }
        Self {
            build: crate::software::current(),
            os,
            supported_os,
            arch: Architecture::native(),
            activity_supported: true,
            stopped_guest: None,
            cores: std::thread::available_parallelism()
                .map(usize::from)
                .unwrap_or_default(),
            free_gib: crate::machine::free_gib().unwrap_or_default(),
            busy,
        }
    }
}
type Request = (Command, oneshot::Sender<bool>);
#[derive(Clone)]
pub(crate) struct Link {
    pub(crate) id: Uuid,
    pub(crate) name: String,
    channel: Arc<Mutex<Option<mpsc::Sender<Request>>>>,
    listener: Option<tokio::task::AbortHandle>,
    capacity: Arc<Mutex<Option<Capacity>>>,
}
impl Link {
    /// Simulate a paired host with the supplied identity, connection and disk
    /// report for scheduling tests. Does not start a listener or perform I/O.
    #[cfg(test)]
    pub(crate) fn reported(id: Uuid, online: bool, free_gib: u64, busy: bool) -> Self {
        Self::reported_platform(
            id,
            online,
            GuestOs::Linux,
            Architecture::Arm64,
            free_gib,
            busy,
        )
    }

    /// Simulate a paired host with an explicit guest OS and processor architecture
    /// for mixed-platform routing tests. Does not start a listener or perform I/O.
    #[cfg(test)]
    pub(crate) fn reported_platform(
        id: Uuid,
        online: bool,
        os: GuestOs,
        arch: Architecture,
        free_gib: u64,
        busy: bool,
    ) -> Self {
        Self::reported_platforms(id, online, vec![os], arch, free_gib, busy)
    }

    /// Simulate a paired host advertising multiple guest operating systems
    /// (for example, a Mac with both Linux and macOS base images ready).
    #[cfg(test)]
    pub(crate) fn reported_platforms(
        id: Uuid,
        online: bool,
        supported_os: Vec<GuestOs>,
        arch: Architecture,
        free_gib: u64,
        busy: bool,
    ) -> Self {
        let primary = supported_os.first().copied().unwrap_or_default();
        Self {
            id,
            listener: None,
            name: "Test computer".into(),
            channel: Arc::new(Mutex::new(online.then(|| mpsc::channel(1).0))),
            capacity: Arc::new(Mutex::new(Some(Capacity {
                os: primary,
                supported_os,
                arch,
                activity_supported: false,
                build: None,
                stopped_guest: None,
                cores: 4,
                free_gib,
                busy,
            }))),
        }
    }
    fn stop(&self) {
        if let Some(task) = &self.listener {
            task.abort()
        }
        *self.channel.lock().unwrap() = None;
    }
    /// Report whether the authenticated computer has an active session.
    pub(crate) fn online(&self) -> bool {
        self.channel.lock().unwrap().is_some()
    }
    /// Return the latest capacity reported by this computer, or None when offline or unknown.
    pub(crate) fn capacity(&self) -> Option<Capacity> {
        if self.online() {
            self.capacity.lock().unwrap().clone()
        } else {
            None
        }
    }
    /// Confirm this paired worker is responding before preparing a guest.
    /// Takes no inputs. Return a pinned connection or fail after a short restart
    /// window. Only the read-only ping can be retried across connections.
    pub(crate) async fn ready_assignment(&self) -> Result<Assignment> {
        timeout(Duration::from_secs(15), async {
            loop {
                if let Ok(worker) = self.assignment()
                    && worker.request(Command::Ping).await.is_ok()
                {
                    return worker;
                }
                sleep(Duration::from_millis(250)).await;
            }
        })
        .await
        .context("The paired computer did not reconnect. Check that it is running and try again.")
    }

    /// Capture this connection for one assignment. Fail when the worker is offline.
    pub(crate) fn assignment(&self) -> Result<Assignment> {
        Ok(Assignment {
            capacity: self.capacity.clone(),
            channel: self
                .channel
                .lock()
                .unwrap()
                .clone()
                .context("The paired computer is offline")?,
        })
    }
}
pub(crate) struct Assignment {
    channel: mpsc::Sender<Request>,
    capacity: Arc<Mutex<Option<Capacity>>>,
}
impl Assignment {
    /// Check the latest heartbeat against the reserved guest OS and architecture
    /// before requesting a guest. Return the worker build when known. Fail on a lost
    /// connection, changed platform, busy worker or insufficient resources.
    pub(crate) fn preparation_build(
        &self,
        expected_os: GuestOs,
        expected_arch: Architecture,
    ) -> Result<Option<crate::software::Build>> {
        let report = self.capacity.lock().unwrap();
        ensure!(
            self.connected(),
            "The paired computer disconnected before preparation. Reconnect it and try again."
        );
        // Older Linux ARM64 workers only acknowledge pings. They still check disk
        // space and reject a second guest locally before creating anything.
        let Some(info) = report.as_ref() else {
            ensure!(
                expected_os == GuestOs::Linux && expected_arch == Architecture::Arm64,
                "The paired computer did not confirm platform support. Check the worker version."
            );
            return Ok(None);
        };
        ensure!(
            info.supports_os(expected_os) && info.arch == expected_arch,
            "The paired computer changed platform. Check the pairing before trying again."
        );
        info.require_available()?;
        Ok(info.build.clone().filter(crate::software::Build::valid))
    }

    /// Return whether the original connection is still active, even if the worker reconnected.
    pub(crate) fn connected(&self) -> bool {
        !self.channel.is_closed()
    }
    /// Return true only for an exit reported for this guest on the original
    /// connection. Missing and legacy reports return false without I/O.
    pub(crate) fn stopped(&self, name: &str) -> bool {
        let report = self.capacity.lock().unwrap();
        self.connected()
            && report
                .as_ref()
                .and_then(|info| info.stopped_guest.as_deref())
                == Some(name)
    }
    /// Return true when the paired worker advertised support for live `Command::Activity` updates.
    /// Older workers omit `activity_supported`, keeping wire compatibility intact.
    pub(crate) fn supports_activity(&self) -> bool {
        self.capacity
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|info| info.activity_supported)
    }

    /// Best-effort delivery of live build activity metadata to a paired worker that supports it.
    /// Never fails a build and never sends `Command::Activity` to older workers.
    pub(crate) async fn send_activity(&self, activity: Option<WorkerActivity>) {
        if self.supports_activity() {
            let _ = self.request(Command::Activity(activity)).await;
        }
    }

    /// Send one command on this connection. Fail on disconnect or worker rejection.
    pub(crate) async fn request(&self, cmd: Command) -> Result<()> {
        let tx = &self.channel;
        let (answer, rx) = oneshot::channel();
        tx.try_send((cmd, answer))
            .map_err(|_| anyhow::anyhow!("The paired computer is busy"))?;
        ensure!(
            rx.await.context("Lost connection to the paired computer")?,
            "The paired computer could not complete this step"
        );
        Ok(())
    }
}
impl Link {
    async fn session(&self, mut stream: impl AsyncRead + AsyncWrite + Unpin) -> Result<()> {
        let (tx, mut rx) = mpsc::channel::<Request>(1);
        let mut interval = tokio::time::interval(Duration::from_secs(4));
        loop {
            let (command, answer) = tokio::select! {
                _=interval.tick()=>(Command::Ping,None),
                Some((cmd,res))=rx.recv()=>(cmd,Some(res)),
            };
            let seconds = match command {
                Command::Prepare(_)
                | Command::PrepareX64(_)
                | Command::PrepareWindowsX64(_)
                | Command::PrepareMacosArm64(_) => 240,
                Command::Dispose(_) => 130,
                _ => 12,
            };
            let reply: Reply = timeout(Duration::from_secs(seconds), async {
                send(&mut stream, &command).await?;
                receive(&mut stream).await
            })
            .await??;
            if matches!(command, Command::Ping) {
                let capacity = match reply {
                    Reply::Ok => None,
                    Reply::Capacity(info) => Some(info),
                    Reply::Failed => anyhow::bail!("Worker unavailable"),
                };
                let capacity = capacity.map(|mut info| {
                    info.build = info.build.filter(crate::software::Build::valid);
                    info
                });
                *self.capacity.lock().unwrap() = capacity;
                *self.channel.lock().unwrap() = Some(tx.clone());
                if let Some(answer) = answer {
                    let _ = answer.send(true);
                }
            } else if let Some(answer) = answer {
                let _ = answer.send(reply == Reply::Ok);
            }
        }
    }
    /// Start the listener configured in root. In Compose, require the published endpoint
    /// to match the paired address and bind inside the container. Return the worker handle
    /// or an error if credentials or the local listening address are invalid.
    pub(crate) async fn open(root: &Path, published: Option<SocketAddrV4>) -> Result<Option<Self>> {
        let path = root.join("manager-link.json");
        if !path.try_exists()? {
            return Ok(None);
        }
        let identity: Identity = serde_json::from_slice(&std::fs::read(path)?)?;
        validate(identity.address)?;
        let bind = if let Some(mapped) = published {
            ensure!(
                mapped.ip() == identity.address.ip()
                    && pairing::WORKER_PORTS.contains(&identity.address.port()),
                "Restore the worker address used during pairing"
            );
            SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, identity.address.port())
        } else {
            identity.address
        };
        let initial = match TcpListener::bind(bind).await {
            Ok(listener) => Some(listener),
            Err(e) if e.kind() == std::io::ErrorKind::AddrNotAvailable => None,
            Err(e) => return Err(e.into()),
        };
        let acceptor = identity.server()?;
        let mut link = Self {
            listener: None,
            capacity: Default::default(),
            id: identity.id,
            name: identity.name,
            channel: Default::default(),
        };
        let active = link.clone();
        let task = tokio::spawn(async move {
            let listener = if let Some(listener) = initial {
                listener
            } else {
                loop {
                    sleep(Duration::from_secs(5)).await;
                    if let Ok(listener) = TcpListener::bind(bind).await {
                        break listener;
                    }
                }
            };
            loop {
                let Ok((socket, _)) = listener.accept().await else {
                    sleep(Duration::from_secs(1)).await;
                    continue;
                };
                if let Ok(Ok(stream)) =
                    timeout(Duration::from_secs(5), acceptor.accept(socket)).await
                    && stream
                        .get_ref()
                        .1
                        .peer_certificates()
                        .and_then(|c| c.first())
                        .is_some_and(|c| c.as_ref() == identity.peer)
                {
                    let _ = active.session(stream).await;
                    *active.channel.lock().unwrap() = None;
                }
            }
        });
        link.listener = Some(task.abort_handle());
        Ok(Some(link))
    }
}

fn activity_file(marker: &Path) -> std::path::PathBuf {
    marker.with_file_name("assigned-activity.json")
}

/// Atomically persist or clear the worker's current build activity next to `assigned-guest`.
fn write_activity(marker: &Path, activity: Option<&WorkerActivity>) -> Result<()> {
    let path = activity_file(marker);
    match activity {
        Some(info) => {
            let bytes = serde_json::to_vec(info)?;
            let tmp = marker.with_file_name(format!("assigned-activity-{}.tmp", Uuid::new_v4()));
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let mut file = opts.open(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            if std::fs::rename(&tmp, &path).is_err() {
                let _ = std::fs::remove_file(&tmp);
                std::fs::write(&path, &bytes)?;
            }
        }
        None => match std::fs::remove_file(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        },
    }
    Ok(())
}

async fn cleanup(marker: &Path) -> Result<()> {
    let _ = write_activity(marker, None);
    if marker.try_exists()? {
        let name = std::fs::read_to_string(marker)?;
        machine::dispose(&name).await?;
        std::fs::remove_file(marker)?;
    }
    Ok(())
}
async fn work(
    stream: &mut (impl AsyncRead + AsyncWrite + Unpin),
    image: &str,
    marker: &Path,
) -> Result<()> {
    // The installer checks this lock on the running service's PID file.
    // Hold it only from the first authenticated heartbeat until disconnect.
    // Closing the file (including on a crash) releases it without a disk write.
    let mut connection = None;
    let mut active: Option<String> = None;
    let mut active_os = GuestOs::native();
    let mut child = None;
    let mut logged_exit = false;
    loop {
        let cmd: Command = timeout(Duration::from_secs(25), receive(stream)).await??;
        if matches!(cmd, Command::Ping) {
            let info = Reply::Capacity(Capacity::heartbeat(
                active.as_deref(),
                child.as_mut(),
                &mut logged_exit,
            )?);
            timeout(Duration::from_secs(8), send(stream, &info)).await??;
            if connection.is_none()
                && let Ok(file) = std::fs::File::open(marker.with_file_name("service.ready"))
                && fs2::FileExt::try_lock_exclusive(&file).is_ok()
            {
                connection = Some(file);
            }
            continue;
        }
        let result: Result<()> = async {
            match cmd {
                Command::Ping => (),
                Command::Activity(info) => {
                    write_activity(marker, info.as_ref())?;
                }
                Command::Prepare(_)
                    if GuestOs::native() != GuestOs::Linux
                        || Architecture::native() != Architecture::Arm64 =>
                {
                    anyhow::bail!("Expected Linux ARM64")
                }
                Command::PrepareX64(_)
                    if GuestOs::native() != GuestOs::Linux
                        || Architecture::native() != Architecture::X64 =>
                {
                    anyhow::bail!("Expected Linux x64")
                }
                Command::PrepareWindowsX64(_)
                    if GuestOs::native() != GuestOs::Windows
                        || Architecture::native() != Architecture::X64 =>
                {
                    anyhow::bail!("Expected Windows x64")
                }
                Command::PrepareMacosArm64(_)
                    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) =>
                {
                    anyhow::bail!("Expected macOS ARM64")
                }
                Command::Prepare(name)
                | Command::PrepareX64(name)
                | Command::PrepareWindowsX64(name) => {
                    ensure!(active.is_none(), "Already busy");
                    let drain = marker.with_file_name("disconnecting");
                    ensure!(!drain.try_exists()?, "Worker is disconnecting");
                    let guest_os = GuestOs::native();
                    let image = crate::images::selected(
                        marker.parent().context("Missing worker folder")?,
                        image,
                    )?;
                    machine::ready_for(guest_os, &image).await?;
                    machine::available(&name).await?;
                    {
                        let _permit = crate::service_permit(
                            marker.parent().context("Missing worker folder")?,
                        )?;
                        create(marker, name.as_bytes())?;
                    }
                    if drain.try_exists()? {
                        std::fs::remove_file(marker)?;
                        anyhow::bail!("Worker is disconnecting");
                    }
                    active = Some(name.clone());
                    active_os = guest_os;
                    logged_exit = false;
                    machine::prepare_for(guest_os, &image, &name).await?;
                }
                Command::PrepareMacosArm64(name) => {
                    ensure!(active.is_none(), "Already busy");
                    let drain = marker.with_file_name("disconnecting");
                    ensure!(!drain.try_exists()?, "Worker is disconnecting");
                    let mac_image = std::env::var("GITTERUP_MACOS_IMAGE")
                        .ok()
                        .filter(|v| !v.trim().is_empty())
                        .unwrap_or_else(|| machine::MACOS_BASE_IMAGE.to_owned());
                    machine::ready_for(GuestOs::Macos, &mac_image).await?;
                    machine::available(&name).await?;
                    {
                        let _permit = crate::service_permit(
                            marker.parent().context("Missing worker folder")?,
                        )?;
                        create(marker, name.as_bytes())?;
                    }
                    if drain.try_exists()? {
                        std::fs::remove_file(marker)?;
                        anyhow::bail!("Worker is disconnecting");
                    }
                    active = Some(name.clone());
                    active_os = GuestOs::Macos;
                    logged_exit = false;
                    machine::prepare_for(GuestOs::Macos, &mac_image, &name).await?;
                }
                Command::Start(name, config) => {
                    ensure!(
                        active.as_ref() == Some(&name) && child.is_none(),
                        "No matching assignment"
                    );
                    logged_exit = false;
                    match machine::listen_for(active_os, &name, config).await {
                        Ok(proc) => child = Some(proc),
                        Err(e) => {
                            eprintln!("Listener failed to start for guest {name}: {e}");
                            return Err(e);
                        }
                    }
                }
                Command::Dispose(name) => {
                    ensure!(
                        active.as_ref().is_none_or(|id| *id == name),
                        "Different assignment"
                    );
                    drop(child.take());
                    cleanup(marker).await?;
                    active = None;
                    active_os = GuestOs::native();
                    logged_exit = false;
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = &result {
            eprintln!("Worker step failed: {e}")
        }
        let reply = if result.is_ok() {
            Reply::Ok
        } else {
            Reply::Failed
        };
        timeout(Duration::from_secs(8), send(stream, &reply)).await??;
    }
}
/// Reconnect to the pinned manager and supervise one guest at a time using the given image.
/// Recover local cleanup before connecting. Return configuration or cleanup errors.
pub(crate) async fn agent(root: &Path, image: &str) -> Result<()> {
    let identity: Identity =
        serde_json::from_slice(&std::fs::read(root.join("worker-link.json"))?)?;
    let connector = identity.client()?;
    let marker = root.join("assigned-guest");
    let mut reported = false;
    cleanup(&marker).await?;
    crate::service_ready(root, "worker")?;
    loop {
        let connect = async {
            let socket = TcpStream::connect(identity.address).await?;
            let stream = connector
                .connect("manager.invalid".try_into()?, socket)
                .await?;
            ensure!(
                stream
                    .get_ref()
                    .1
                    .peer_certificates()
                    .and_then(|c| c.first())
                    .is_some_and(|c| c.as_ref() == identity.peer),
                "Unexpected manager"
            );
            Ok::<_, anyhow::Error>(stream)
        };
        match timeout(Duration::from_secs(10), connect).await {
            Ok(Ok(mut stream)) => {
                reported = false;
                let _ = work(&mut stream, image, &marker).await;
                cleanup(&marker).await?;
            }
            Ok(Err(e)) if !reported => {
                eprintln!("Cannot reach the manager: {e}");
                reported = true;
            }
            Err(_) if !reported => {
                eprintln!("Manager connection timed out");
                reported = true;
            }
            _ => (),
        }
        sleep(Duration::from_secs(3)).await;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn manual_and_automatic_runs_share_the_processor_limit() {
        let mut report: Capacity =
            serde_json::from_str(r#"{"cores":3,"free_gib":15,"busy":false}"#).unwrap();
        assert!(!report.available());
        assert!(
            report
                .require_available()
                .unwrap_err()
                .to_string()
                .contains("four processor cores")
        );
        report.cores = 4;
        assert!(report.available());
        assert!(report.require_available().is_ok());
    }

    #[test]
    fn old_workers_and_new_labels_agree() {
        let old: Capacity =
            serde_json::from_str(r#"{"cores":4,"free_gib":18,"busy":false}"#).unwrap();
        assert_eq!(old.os, GuestOs::Linux);
        assert_eq!(old.arch, Architecture::Arm64);
        assert!(!old.activity_supported);
        assert!(Capacity::current(false).activity_supported);
        assert_eq!(serde_json::to_value(old.arch).unwrap(), "ARM64");
        assert!(matches!(
            old.arch.prepare("sample".into()),
            Command::Prepare(_)
        ));
        let x64: Capacity =
            serde_json::from_str(r#"{"arch":"X64","cores":4,"free_gib":18,"busy":false}"#).unwrap();
        assert_eq!(x64.os, GuestOs::Linux);
        assert_eq!(serde_json::to_value(x64.arch).unwrap(), "X64");
        assert!(matches!(
            x64.arch.prepare("sample".into()),
            Command::PrepareX64(_)
        ));
        let win: Capacity = serde_json::from_str(
            r#"{"os":"Windows","arch":"X64","cores":8,"free_gib":120,"busy":false}"#,
        )
        .unwrap();
        assert_eq!(win.os, GuestOs::Windows);
        assert_eq!(win.arch, Architecture::X64);
        assert!(matches!(
            win.os.prepare(win.arch, "sample".into()).unwrap(),
            Command::PrepareWindowsX64(_)
        ));
        assert!(win.matches(GuestOs::Windows, Some(Architecture::X64)));
        assert!(!win.matches(GuestOs::Linux, None));
        let dual_mac: Capacity = serde_json::from_str(
            r#"{"os":"Linux","supported_os":["Linux","macOS"],"arch":"ARM64","cores":10,"free_gib":120,"busy":false}"#,
        )
        .unwrap();
        assert!(dual_mac.matches(GuestOs::Linux, Some(Architecture::Arm64)));
        assert!(dual_mac.matches(GuestOs::Macos, Some(Architecture::Arm64)));
        assert!(!dual_mac.matches(GuestOs::Windows, Some(Architecture::X64)));
        assert!(matches!(
            GuestOs::Macos.prepare(Architecture::Arm64, "sample".into()).unwrap(),
            Command::PrepareMacosArm64(_)
        ));
        assert!(GuestOs::Macos.prepare(Architecture::X64, "sample".into()).is_err());
        assert!(serde_json::from_str::<Architecture>(r#""other""#).is_err());
    }

    use super::*;
    fn identities() -> (Identity, Identity) {
        pair("127.0.0.1:34567".parse().unwrap(), "Example".into()).unwrap()
    }
    async fn authenticated(manager: &Identity, worker: &Identity) -> bool {
        let (a, b) = tokio::io::duplex(16384);
        let server = manager.server().unwrap();
        let client = worker.client().unwrap();
        let (left, right) = tokio::join!(
            server.accept(a),
            client.connect("manager.invalid".try_into().unwrap(), b)
        );
        left.is_ok() && right.is_ok()
    }
    #[tokio::test]
    async fn both_peers_must_be_known() {
        let (m, w) = identities();
        assert!(authenticated(&m, &w).await);
        let (_, mut wrong) = identities();
        wrong.peer = m.certificate.clone();
        assert!(!authenticated(&m, &wrong).await);
        let (mut other, _) = identities();
        other.peer = w.certificate.clone();
        assert!(!authenticated(&other, &w).await);
    }
    #[tokio::test]
    async fn connection_signal_requires_a_heartbeat_and_ends_with_the_session() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        crate::service_ready(&root, "worker").unwrap();
        let marker = root.join("assigned-guest");
        let file = std::fs::File::open(root.join("service.ready")).unwrap();
        let (mut manager, mut worker) = tokio::io::duplex(4096);
        let task = tokio::spawn(async move { work(&mut worker, "dummy", &marker).await });
        fs2::FileExt::try_lock_shared(&file).unwrap();
        fs2::FileExt::unlock(&file).unwrap();
        send(&mut manager, &Command::Ping).await.unwrap();
        assert!(matches!(
            receive::<Reply>(&mut manager).await.unwrap(),
            Reply::Capacity(_)
        ));
        assert_eq!(
            fs2::FileExt::try_lock_shared(&file).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        drop(manager);
        assert!(task.await.unwrap().is_err());
        fs2::FileExt::try_lock_shared(&file).unwrap();
        drop(file);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn activity_command_persists_and_clears_worker_activity_file() {
        let root = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        let marker = root.join("assigned-guest");
        let activity_path = root.join("assigned-activity.json");
        let (mut manager, mut worker) = tokio::io::duplex(4096);
        let task = tokio::spawn(async move { work(&mut worker, "dummy", &marker).await });

        let sample = WorkerActivity {
            project: "example/app".into(),
            title: "CI · build".into(),
            stage: "Running".into(),
            started_at: 1_700_000_000,
        };
        send(&mut manager, &Command::Activity(Some(sample.clone())))
            .await
            .unwrap();
        assert!(receive::<Reply>(&mut manager).await.unwrap() == Reply::Ok);
        let saved: WorkerActivity =
            serde_json::from_slice(&std::fs::read(&activity_path).unwrap()).unwrap();
        assert_eq!(saved, sample);

        send(&mut manager, &Command::Activity(None)).await.unwrap();
        assert!(receive::<Reply>(&mut manager).await.unwrap() == Reply::Ok);
        assert!(!activity_path.exists());

        drop(manager);
        assert!(task.await.unwrap().is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn no_start_without_matching_guest() {
        let (mut m, mut w) = tokio::io::duplex(4096);
        let file = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let task = tokio::spawn(async move { work(&mut w, "dummy", &file).await });
        send(&mut m, &Command::Start("wrong".into(), "unused".into()))
            .await
            .unwrap();
        assert!(receive::<Reply>(&mut m).await.unwrap() == Reply::Failed);
        drop(m);
        assert!(task.await.unwrap().is_err());
    }
    #[tokio::test]
    async fn cleanup_survives_read_only_storage() {
        storage_failure(None).await;
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires the dedicated memory drive in tests/storage-pressure.sh"]
    async fn cleanup_survives_full_storage() {
        let path = std::path::Path::new("/trial");
        assert!(
            std::fs::read_to_string("/proc/self/mountinfo")
                .unwrap()
                .lines()
                .any(|line| line.split_whitespace().nth(4) == Some("/trial")
                    && line.contains(" - tmpfs "))
        );
        assert_eq!(fs2::total_space(path).unwrap(), 8 * 1024 * 1024);
        assert_eq!(crate::machine::storage_dir().unwrap(), path);
        assert_eq!(crate::machine::free_gib().unwrap(), 0);
        assert!(!Capacity::current(false).available());
        let dir = path.join(Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        storage_failure(Some(&dir)).await;
        std::fs::remove_dir_all(dir).unwrap();
    }

    async fn storage_failure(dir: Option<&std::path::Path>) {
        use std::io::Write;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let mut manager = crate::tests::fixture();
        manager.serving = true;
        if let Some(root) = dir {
            manager.db = crate::database(&root.join("jobs.sqlite")).unwrap();
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        manager
            .gh
            .use_test_server(listener.local_addr().unwrap().port());
        let (tx, mut rx) = mpsc::channel(1);
        let worker = Link {
            listener: None,
            capacity: Default::default(),
            id: Uuid::new_v4(),
            name: "Example".into(),
            channel: Arc::new(Mutex::new(Some(tx))),
        };
        manager.computers = pairing::Computers::new(Default::default(), Some(worker), None);
        manager
            .set_allowed(crate::placement::Allowed {
                local: true,
                worker: Some(manager.computers.worker().unwrap().id),
            })
            .unwrap();
        let (mut job, _) = manager.start(crate::Scenario::Project, true).unwrap();
        job.stage = "running".into();
        job.result = Some("success".into());
        let name = job.name.clone();
        let count = Arc::new(AtomicUsize::new(0));
        let deleted = count.clone();
        let routes = axum::Router::new()
            .route(
                "/actions/runners",
                axum::routing::get(move || async move {
                    axum::Json(serde_json::json!({"runners":[{"name":name,"id":7,"busy":false}]}))
                }),
            )
            .route(
                "/actions/runners/7",
                axum::routing::delete(move || async move {
                    deleted.fetch_add(1, Ordering::SeqCst);
                    axum::http::StatusCode::NO_CONTENT
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        if let Some(root) = dir {
            let mut file = std::fs::File::create_new(root.join("fill")).unwrap();
            assert_eq!(
                file.write_all(&vec![0; 8 * 1024 * 1024])
                    .unwrap_err()
                    .raw_os_error(),
                Some(28)
            );
            assert_eq!(fs2::available_space(root).unwrap(), 0);
        } else {
            manager
                .db
                .lock()
                .unwrap()
                .execute_batch("PRAGMA query_only=ON")
                .unwrap();
        }
        let copy = manager.clone();
        let mut finishing = job.clone();
        let task = tokio::spawn(async move {
            copy.finish(&mut finishing).await.unwrap();
            copy.release(&finishing);
        });
        timeout(Duration::from_secs(5), async {
            let (cmd, ack) = rx.recv().await.unwrap();
            assert!(matches!(cmd,Command::Dispose(n) if n==job.name));
            ack.send(true).unwrap();
            while !manager.active.lock().unwrap()[&job.worker_id].saving {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(manager.cancel(&job.name).is_err());
        assert!(manager.start(crate::Scenario::Check, true).is_err());
        assert_eq!(manager.occupancy().unwrap().len(), 1);
        if let Some(root) = dir {
            std::fs::remove_file(root.join("fill")).unwrap();
        } else {
            manager
                .db
                .lock()
                .unwrap()
                .execute_batch("PRAGMA query_only=OFF")
                .unwrap();
        }
        timeout(Duration::from_secs(8), task)
            .await
            .unwrap()
            .unwrap();
        let jobs = manager.jobs().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].cleanup, "clean");
        assert_eq!(jobs[0].result.as_deref(), Some("success"));
        assert!(manager.occupancy().unwrap().is_empty());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        assert!(rx.try_recv().is_err());
        server.abort();
    }

    #[tokio::test]
    async fn guest_removal_does_not_free_the_slot_before_github_releases_it() {
        use tokio::sync::Notify;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut manager = crate::tests::fixture();
        manager
            .gh
            .use_test_server(listener.local_addr().unwrap().port());
        let release = Arc::new(Notify::new());
        let gate = release.clone();
        let routes = axum::Router::new().route(
            "/actions/runners",
            axum::routing::get(move || {
                let gate = gate.clone();
                async move {
                    gate.notified().await;
                    axum::Json(serde_json::json!({"runners":[]}))
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let (tx, mut rx) = mpsc::channel(1);
        let worker = Link {
            listener: None,
            capacity: Default::default(),
            id: Uuid::new_v4(),
            name: "Example".into(),
            channel: Arc::new(Mutex::new(Some(tx))),
        };
        manager.computers = pairing::Computers::new(Default::default(), Some(worker), None);
        manager
            .set_allowed(crate::placement::Allowed {
                local: true,
                worker: Some(manager.computers.worker().unwrap().id),
            })
            .unwrap();
        let (mut job, _) = manager.start(crate::Scenario::Project, true).unwrap();
        job.stage = "running".into();
        job.result = Some("interrupted".into());
        let mut finishing = job.clone();
        let copy = manager.clone();
        let task = tokio::spawn(async move { copy.finish(&mut finishing).await.unwrap() });
        let (cmd, ack) = timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(cmd, Command::Dispose(name) if name == job.name));
        assert_eq!(manager.jobs().unwrap()[0].stage, "cleaning");
        ack.send(true).unwrap();
        timeout(Duration::from_secs(3), async {
            while manager.jobs().unwrap()[0].stage != "releasing" {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(manager.jobs().unwrap()[0].cleanup, "pending");
        assert_eq!(manager.occupancy().unwrap().len(), 1);
        assert!(manager.start(crate::Scenario::Check, true).is_err());
        release.notify_one();
        timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap();
        manager.release(&job);
        assert!(manager.occupancy().unwrap().is_empty());
        assert_eq!(manager.jobs().unwrap()[0].cleanup, "clean");
        assert!(manager.start(crate::Scenario::Check, true).is_ok());
        server.abort();
    }
    #[tokio::test]
    async fn lost_access_after_preparation_keeps_the_slot_until_verified() {
        use axum::response::IntoResponse;
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut manager = crate::tests::fixture();
        manager
            .gh
            .use_test_server(listener.local_addr().unwrap().port());
        let denied = Arc::new(AtomicBool::new(true));
        let access = denied.clone();
        let routes = axum::Router::new().route(
            "/actions/runners",
            axum::routing::get(move || {
                let blocked = access.load(Ordering::SeqCst);
                async move {
                    if blocked {
                        axum::http::StatusCode::FORBIDDEN.into_response()
                    } else {
                        axum::Json(serde_json::json!({"runners":[]})).into_response()
                    }
                }
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let (tx, mut rx) = mpsc::channel(1);
        let worker = Link::reported(Uuid::new_v4(), true, 30, false);
        *worker.channel.lock().unwrap() = Some(tx);
        manager.computers = pairing::Computers::new(Default::default(), Some(worker), None);
        manager
            .set_allowed(crate::placement::Allowed {
                local: true,
                worker: Some(manager.computers.worker().unwrap().id),
            })
            .unwrap();
        let (mut job, _) = manager.start(crate::Scenario::Project, true).unwrap();
        job.stage = "preparing".into();
        job.result = Some("error".into());
        let name = job.name.clone();
        let responder = tokio::spawn(async move {
            for _ in 0..2 {
                let (command, answer) = rx.recv().await.unwrap();
                assert!(matches!(command,Command::Dispose(id) if id==name));
                answer.send(true).unwrap();
            }
        });
        manager.finish(&mut job).await.unwrap();
        manager.release(&job);
        assert_eq!(job.cleanup, "blocked");
        assert!(
            job.cleanup_help
                .as_deref()
                .unwrap()
                .contains("denied access")
        );
        assert!(manager.start(crate::Scenario::Project, true).is_err());
        denied.store(false, Ordering::SeqCst);
        manager.recover_one(job).await.unwrap();
        responder.await.unwrap();
        let history = manager.jobs().unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].cleanup, "clean");
        assert!(history[0].cleanup_help.is_none());
        assert!(manager.occupancy().unwrap().is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn reconnect_only_disposes_the_original_guest_once() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut manager = crate::tests::fixture();
        manager
            .gh
            .use_test_server(listener.local_addr().unwrap().port());
        let routes = axum::Router::new().route(
            "/actions/runners",
            axum::routing::get(|| async { axum::Json(serde_json::json!({"runners":[]})) }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let worker = Link::reported(Uuid::new_v4(), false, 30, false);
        manager.computers = pairing::Computers::new(Default::default(), Some(worker.clone()), None);
        let mut job = crate::Job::new(&manager.project, crate::Scenario::Check);
        job.worker_id = Some(worker.id);
        job.result = Some("error".into());
        job.finished = Some(crate::now());
        job.cleanup = "blocked".into();
        job.stage = "reconnect".into();
        manager.save(&job).unwrap();
        manager.resume_cleanup().unwrap();
        assert!(manager.active.lock().unwrap().is_empty());

        let (tx, mut rx) = mpsc::channel(1);
        *worker.channel.lock().unwrap() = Some(tx);
        job.worker_id = Some(Uuid::new_v4());
        manager.save(&job).unwrap();
        manager.resume_cleanup().unwrap();
        assert!(manager.active.lock().unwrap().is_empty());
        job.worker_id = Some(worker.id);
        job.stage = "attention".into();
        manager.save(&job).unwrap();
        manager.resume_cleanup().unwrap();
        assert!(manager.active.lock().unwrap().is_empty());

        job.stage = "reconnect".into();
        manager.save(&job).unwrap();
        manager.set_checks(false).unwrap();
        manager.resume_cleanup().unwrap();
        manager.resume_cleanup().unwrap();
        assert!(manager.start_recovery(&job.name).is_err());
        let (cmd, reply) = timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(cmd,Command::Dispose(name) if name==job.name));
        reply.send(true).unwrap();
        timeout(Duration::from_secs(3), async {
            while !manager.active.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        manager.resume_cleanup().unwrap();
        assert!(rx.try_recv().is_err());
        let saved = manager.jobs().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].cleanup, "clean");
        assert_eq!(saved[0].result.as_deref(), Some("error"));
        assert!(manager.checks_disabled().unwrap());
        server.abort();
    }

    #[test]
    fn separate_computers_hold_independent_reservations() {
        let (tx, _rx) = mpsc::channel(1);
        let link = Link {
            listener: None,
            capacity: Default::default(),
            id: Uuid::new_v4(),
            name: "Example".into(),
            channel: Arc::new(Mutex::new(Some(tx))),
        };
        let mut a = crate::tests::fixture();
        a.computers = pairing::Computers::new(Default::default(), Some(link), None);
        let mut b = a.clone();
        b.project = "another/project".into();
        let both = crate::placement::Allowed {
            local: true,
            worker: Some(a.computers.worker().unwrap().id),
        };
        a.set_allowed(both).unwrap();
        b.set_allowed(both).unwrap();
        let (mut local, local_stop) = a.start(crate::Scenario::Check, false).unwrap();
        let (mut remote, remote_stop) = b.start(crate::Scenario::Check, true).unwrap();
        assert_eq!(a.occupancy().unwrap().len(), 2);
        assert!(a.start(crate::Scenario::Check, true).is_err());
        assert!(b.start(crate::Scenario::Check, false).is_err());
        assert!(a.cancel(&remote.name).is_err());
        assert!(b.start_recovery(&remote.name).is_err());
        a.cancel(&local.name).unwrap();
        assert!(*local_stop.borrow() && !*remote_stop.borrow());
        local.cleanup = "clean".into();
        a.save(&local).unwrap();
        a.release(&local);
        let (next, _) = b.start(crate::Scenario::Check, false).unwrap();
        a.release(&local);
        assert_ne!(next.name, local.name);
        assert_eq!(a.active.lock().unwrap().len(), 2);
        remote.cleanup = "blocked".into();
        b.save(&remote).unwrap();
        b.release(&remote);
        assert!(a.start(crate::Scenario::Check, true).is_err());
        assert_eq!(a.active.lock().unwrap().len(), 1);
    }
    #[tokio::test]
    async fn stopped_listener_keeps_its_slot_until_disposal() {
        let link = Link::reported(Uuid::new_v4(), true, 32, false);
        let (tx, rx) = mpsc::channel(1);
        *link.channel.lock().unwrap() = Some(tx);
        let assignment = link.assignment().unwrap();
        let mut child = tokio::process::Command::new("false").spawn().unwrap();
        child.wait().await.unwrap();
        assert!(!assignment.stopped("first"));
        let mut logged_exit = false;
        for _ in 0..2 {
            let info =
                Capacity::heartbeat(Some("first"), Some(&mut child), &mut logged_exit).unwrap();
            assert!(info.busy && !info.available());
            assert!(logged_exit);
            let wire = serde_json::to_vec(&info).unwrap();
            *link.capacity.lock().unwrap() = Some(serde_json::from_slice(&wire).unwrap());
            assert!(assignment.stopped("first"));
            assert!(!assignment.stopped("next"));
        }
        drop(rx);
        assert!(!assignment.stopped("first"));
        assert!(
            Capacity::heartbeat(None, None, &mut false)
                .unwrap()
                .stopped_guest
                .is_none()
        );
    }

    #[test]
    fn preparation_checks_the_current_connection_and_processor() {
        let link = Link::reported(Uuid::new_v4(), false, 20, false);
        let (tx, rx) = mpsc::channel(1);
        *link.channel.lock().unwrap() = Some(tx);
        let worker = link.assignment().unwrap();
        let check = || worker.preparation_build(GuestOs::Linux, Architecture::Arm64);
        assert!(check().is_ok());
        assert!(worker.preparation_build(GuestOs::Linux, Architecture::X64).is_err());
        assert!(worker.preparation_build(GuestOs::Windows, Architecture::X64).is_err());
        link.capacity.lock().unwrap().as_mut().unwrap().busy = true;
        assert!(check().err().unwrap().to_string().contains("busy"));
        {
            let mut report = link.capacity.lock().unwrap();
            let info = report.as_mut().unwrap();
            info.busy = false;
            info.cores = 2;
        }
        assert!(
            check()
                .err()
                .unwrap()
                .to_string()
                .contains("four processor cores")
        );
        *link.capacity.lock().unwrap() = None;
        assert!(check().unwrap().is_none());
        assert!(worker.preparation_build(GuestOs::Linux, Architecture::X64).is_err());
        assert!(worker.preparation_build(GuestOs::Windows, Architecture::X64).is_err());
        drop(rx);
        assert!(check().is_err());
    }

    #[tokio::test]
    async fn preparation_uses_the_confirmed_report_after_reservation() {
        use axum::{Json, Router, routing::get};
        use serde_json::json;
        let mut manager = crate::tests::fixture();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        manager
            .gh
            .use_test_server(listener.local_addr().unwrap().port());
        let routes=Router::new()
            .route("/",get(||async {Json(json!({"private":true,"archived":false,"fork":false,"default_branch":"main","id":12}))}))
            .route("/commits/HEAD",get(||async {Json(json!({"sha":"original"}))}))
            .route("/contents/.github/workflows/gitterup-check.yml",get(||async{crate::github::SOURCE}));
        let server = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let link = Link::reported(Uuid::new_v4(), false, 20, false);
        let mut report = link.capacity.lock().unwrap().clone().unwrap();
        manager.computers = pairing::Computers::new(Default::default(), Some(link.clone()), None);
        manager
            .set_allowed(crate::placement::Allowed {
                local: true,
                worker: Some(link.id),
            })
            .unwrap();

        let (stream, mut peer) = tokio::io::duplex(4096);
        let worker = link.clone();
        let serving = tokio::spawn(async move { worker.session(stream).await });
        timeout(Duration::from_secs(3), async {
            assert!(matches!(
                receive::<Command>(&mut peer).await.unwrap(),
                Command::Ping
            ));
            send(&mut peer, &Reply::Capacity(report.clone()))
                .await
                .unwrap();
            while !link.online() {
                tokio::task::yield_now().await;
            }
            let (job, stop) = manager.start(crate::Scenario::Check, true).unwrap();
            // The worker had space at reservation, but not when GitHub replied.
            report.free_gib = 9;
            let acknowledge = async {
                assert!(matches!(
                    receive::<Command>(&mut peer).await.unwrap(),
                    Command::Ping
                ));
                send(&mut peer, &Reply::Capacity(report)).await.unwrap();
            };
            let (result, ()) = tokio::join!(manager.drive(job, stop), acknowledge);
            let saved = result.unwrap();
            assert!(saved.detail.unwrap().contains("9 GiB"));
            assert!(saved.no_cleanup && saved.run_id.is_none() && saved.runner_id.is_none());
            assert_eq!(saved.cleanup, "clean");
            assert!(manager.occupancy().unwrap().is_empty());
            assert!(manager.active.lock().unwrap().is_empty());
        })
        .await
        .unwrap();
        serving.abort();
        server.abort();
    }

    #[tokio::test]
    async fn restart_before_preparation_retries_only_the_probe() {
        let link = Link::reported(Uuid::new_v4(), true, 20, false);
        let (stale, mut old) = mpsc::channel(1);
        *link.channel.lock().unwrap() = Some(stale);
        let manager = link.clone();
        let check = tokio::spawn(async move {
            let worker = manager.ready_assignment().await.unwrap();
            worker
                .preparation_build(GuestOs::Linux, Architecture::Arm64)
                .unwrap();
            worker
                .request(Command::Prepare("example".into()))
                .await
                .unwrap();
        });
        let (first, reply) = old.recv().await.unwrap();
        assert!(matches!(first, Command::Ping));
        drop(old);
        drop(reply);

        let (session, mut peer) = tokio::io::duplex(4096);
        let manager = link.clone();
        let serving = tokio::spawn(async move { manager.session(session).await });
        timeout(Duration::from_secs(3),async {
            // An initial heartbeat publishes the replacement connection.
            // The next ping confirms it before the first prepare request.
            for _ in 0..2 {
                assert!(matches!(receive::<Command>(&mut peer).await.unwrap(),Command::Ping));
                let report = link.capacity.lock().unwrap().clone().unwrap();
                send(&mut peer,&Reply::Capacity(report)).await.unwrap();
            }
            assert!(matches!(receive::<Command>(&mut peer).await.unwrap(),Command::Prepare(name) if name=="example"));
            send(&mut peer,&Reply::Ok).await.unwrap();
            check.await.unwrap();
        }).await.unwrap();
        serving.abort();
    }

    #[tokio::test]
    async fn reconnect_does_not_inherit_an_assignment() {
        let (tx, rx) = mpsc::channel(1);
        let link = Link {
            listener: None,
            capacity: Default::default(),
            id: Uuid::new_v4(),
            name: "Example".into(),
            channel: Arc::new(Mutex::new(Some(tx))),
        };
        let previous = link.assignment().unwrap();
        drop(rx);
        let (next, mut receiver) = mpsc::channel(1);
        *link.channel.lock().unwrap() = Some(next);
        assert!(link.assignment().unwrap().connected());
        assert!(!previous.connected());
        assert!(previous.request(Command::Ping).await.is_err());
        assert!(receiver.try_recv().is_err());
    }
    #[test]
    fn no_public_listener() {
        assert!(pair("0.0.0.0:34567".parse().unwrap(), "Example".into()).is_err());
    }
}
