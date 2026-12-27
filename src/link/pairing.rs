//! Temporary enrollment. Discovery identifies candidate endpoints only. A password-
//! authenticated exchange protects the certificate exchange and the manager confirms
//! the computer before it can connect. Each private key stays on its own computer.
use super::*;
use anyhow::{anyhow, bail};
use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::Aead};
use rand::{Rng, rngs::OsRng};
use serde_json::{Value, json};
use spake2::{Ed25519Group, Identity as Party, Password, Spake2};
use std::{net::Ipv4Addr, path::PathBuf};
use tokio::{net::UdpSocket, time::Instant};

const DISCOVERY: u16 = 45974;
const PROBE: &[u8] = b"gitterup-discover-v1";
const LIFETIME: Duration = Duration::from_secs(300);
const ATTEMPTS: usize = 5;

fn name_ok(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 48 && !name.chars().any(char::is_control)
}
fn addresses() -> Vec<Ipv4Addr> {
    let mut addresses = Vec::new();
    for interface in if_addrs::get_if_addrs().unwrap_or_default() {
        if let std::net::IpAddr::V4(ip) = interface.ip()
            && !ip.is_loopback()
            && validate(SocketAddrV4::new(ip, DISCOVERY)).is_ok()
            && !addresses.contains(&ip)
        {
            addresses.push(ip);
        }
    }
    addresses.sort_by_key(|ip| !ip.is_private());
    addresses
}
/// A manager discovered via LAN UDP broadcast during worker pairing.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct DiscoveredManager {
    pub(crate) name: String,
    pub(crate) address: SocketAddrV4,
}

/// Return a short human-readable display name for this computer.
/// Uses the macOS ComputerName or Windows COMPUTERNAME when available and falls back to hostname.
pub(crate) fn local_hostname() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(output) = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        && output.status.success()
    {
        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if name_ok(&value) {
            return value;
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(value) = std::env::var("COMPUTERNAME") {
        let value = value.trim().to_owned();
        if name_ok(&value) {
            return value;
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(output) = std::process::Command::new("hostname")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            && output.status.success()
        {
            let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if name_ok(&value) {
                return value;
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    if let Ok(output) = std::process::Command::new("hostname").arg("-s").output()
        && output.status.success()
    {
        let value = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if name_ok(&value) {
            return value;
        }
    }
    if cfg!(target_os = "windows") {
        "Windows worker".into()
    } else {
        "Build Mac".into()
    }
}

async fn advertise(socket: UdpSocket, address: SocketAddrV4, name: String) {
    let mut buf = [0; 64];
    let payload = serde_json::to_vec(&json!({
        "port": address.port(),
        "name": name,
    }))
    .unwrap_or_else(|_| address.port().to_be_bytes().to_vec());
    while let Ok((n, peer)) = socket.recv_from(&mut buf).await {
        if &buf[..n] != PROBE {
            continue;
        }
        if let std::net::SocketAddr::V4(remote) = peer
            && validate(remote).is_ok()
        {
            let _ = socket.send_to(&payload, remote).await;
        }
    }
}

/// Scan the local network for GitterUp managers currently open for pairing.
/// Return all distinct responding managers sorted by name, or an empty list if none answer.
pub(crate) async fn discover_all() -> Result<Vec<DiscoveredManager>> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await?;
    socket.set_broadcast(true)?;
    for _ in 0..2 {
        socket
            .send_to(PROBE, (Ipv4Addr::BROADCAST, DISCOVERY))
            .await?;
        let found = collect_replies(&socket, DISCOVERY).await?;
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(Vec::new())
}

async fn discover() -> Result<SocketAddrV4> {
    let found = discover_all().await?;
    match found.as_slice() {
        [only] => Ok(only.address),
        [] => bail!("No computer found. Try again or enter the address shown beside the code."),
        _ => bail!("Several managers answered. Select a manager or enter its address."),
    }
}

// Listen for a full response window and return every distinct valid manager that answered.
// Accepts both JSON replies ({port, name}) and legacy 2-byte big-endian port replies.
async fn collect_replies(socket: &UdpSocket, port: u16) -> Result<Vec<DiscoveredManager>> {
    let mut buf = [0; 512];
    let mut found: Vec<DiscoveredManager> = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(800);
    while Instant::now() < deadline {
        let Ok(packet) = tokio::time::timeout_at(deadline, socket.recv_from(&mut buf)).await else {
            break;
        };
        let (len, std::net::SocketAddr::V4(peer)) = packet? else {
            continue;
        };
        if peer.port() != port {
            continue;
        }
        let parsed = if len == 2 {
            Some((u16::from_be_bytes([buf[0], buf[1]]), peer.ip().to_string()))
        } else {
            serde_json::from_slice::<Value>(&buf[..len])
                .ok()
                .and_then(|v| {
                    let p = u16::try_from(v["port"].as_u64()?).ok()?;
                    let name = v["name"]
                        .as_str()
                        .filter(|s| name_ok(s))
                        .map(str::to_owned)
                        .unwrap_or_else(|| peer.ip().to_string());
                    Some((p, name))
                })
        };
        let Some((listen_port, name)) = parsed else {
            continue;
        };
        let address = SocketAddrV4::new(*peer.ip(), listen_port);
        if validate(address).is_err() {
            continue;
        }
        if let Some(existing) = found.iter_mut().find(|m| m.address == address) {
            if existing.name == peer.ip().to_string() && name != existing.name {
                existing.name = name;
            }
        } else {
            found.push(DiscoveredManager { name, address });
        }
    }
    found.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.address.cmp(&b.address))
    });
    Ok(found)
}

#[derive(Serialize, Deserialize)]
struct Hello {
    name: String,
    certificate: Vec<u8>,
}
#[derive(Serialize, Deserialize)]
struct Welcome {
    name: String,
    certificate: Vec<u8>,
    id: Uuid,
}

async fn exchange(stream: &mut TcpStream, code: &str, manager: bool) -> Result<ChaCha20Poly1305> {
    let password = Password::new(code.as_bytes());
    let a = Party::new(b"gitterup-worker-v1");
    let b = Party::new(b"gitterup-manager-v1");
    let (state, bytes) = if manager {
        Spake2::<Ed25519Group>::start_b(&password, &a, &b)
    } else {
        Spake2::<Ed25519Group>::start_a(&password, &a, &b)
    };
    send(stream, &bytes).await?;
    let other: Vec<u8> = receive(stream).await?;
    let key = state
        .finish(&other)
        .map_err(|_| anyhow!("Invalid pairing request"))?;
    ChaCha20Poly1305::new_from_slice(&key).map_err(|_| anyhow!("Pairing failed"))
}
// Each exchange creates a fresh key and sends exactly one message per direction.
fn seal(cipher: &ChaCha20Poly1305, direction: u8, data: &impl Serialize) -> Result<Vec<u8>> {
    cipher
        .encrypt(
            Nonce::from_slice(&[direction; 12]),
            serde_json::to_vec(data)?.as_slice(),
        )
        .map_err(|_| anyhow!("Could not protect the message"))
}
fn open<T: DeserializeOwned>(cipher: &ChaCha20Poly1305, direction: u8, data: &[u8]) -> Result<T> {
    let plain = cipher
        .decrypt(Nonce::from_slice(&[direction; 12]), data)
        .map_err(|_| anyhow!("Code not accepted. Check the code and try again."))?;
    Ok(serde_json::from_slice(&plain)?)
}

#[derive(Deserialize)]
struct Join {
    code: String,
    name: String,
    address: Option<SocketAddrV4>,
}
async fn enroll(root: &Path, request: Join) -> Result<String> {
    ensure!(
        request.code.len() == 8
            && request.code.bytes().all(|b| b.is_ascii_digit())
            && name_ok(&request.name),
        "Enter the eight digits and a short computer name."
    );
    let file = root.join("worker-link.json");
    ensure!(
        !file.try_exists()?
            && !root.join("manager-link.json").try_exists()?
            && !root.join("paired-workers").try_exists()?,
        "This computer is already connected."
    );
    let address = match request.address {
        Some(addr) => addr,
        None => discover().await?,
    };
    validate(address)?;
    let mut stream = timeout(Duration::from_secs(6), TcpStream::connect(address))
        .await
        .context("Manager did not respond")??;
    let key = rcgen::generate_simple_self_signed(vec!["worker.invalid".into()])?;
    let cipher = timeout(
        Duration::from_secs(6),
        exchange(&mut stream, &request.code, false),
    )
    .await??;
    let hello = Hello {
        name: request.name.clone(),
        certificate: key.cert.der().to_vec(),
    };
    send(&mut stream, &seal(&cipher, 1, &hello)?).await?;
    let reply: Vec<u8> = timeout(LIFETIME, receive(&mut stream))
        .await
        .context("Code expired")?
        .context("Check the code or request a new one.")?;
    let welcome: Welcome = open(&cipher, 2, &reply)?;
    ensure!(name_ok(&welcome.name), "Unexpected manager name");
    let identity = Identity {
        id: welcome.id,
        address,
        name: request.name,
        certificate: hello.certificate,
        private: key.signing_key.serialize_der(),
        peer: welcome.certificate,
    };
    identity.client()?;
    create(&file, &serde_json::to_vec(&identity)?)?;
    Ok(welcome.name)
}

/// Accept a short-lived code and computer name through stdin. Return only the manager
/// name to the installer. Fail on timeout, rejected confirmation or invalid identity.
pub(crate) async fn from_input(root: &Path) -> Result<()> {
    let mut bytes = vec![];
    timeout(
        Duration::from_secs(10),
        tokio::io::stdin().take(4096).read_to_end(&mut bytes),
    )
    .await??;
    let data = serde_json::from_slice(&bytes).context("Check the computer address and retry.")?;
    let name = enroll(root, data).await?;
    println!("{}", json!({"manager":name}));
    Ok(())
}

struct Pending {
    discoverable: bool,
    code: String,
    name: String,
    address: SocketAddrV4,
    deadline: Instant,
    failed: usize,
    id: Uuid,
    candidate: Option<String>,
    approval: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::AbortHandle>,
    committing: bool,
}
#[derive(Default)]
struct State {
    pending: Option<Pending>,
    workers: Vec<(PathBuf, Link)>,
    message: Option<String>,
}
#[derive(Clone, Default)]
pub(crate) struct Computers {
    pub(crate) published: Option<SocketAddrV4>,
    pub(crate) root: PathBuf,
    state: Arc<Mutex<State>>,
}

// Port 5785 belongs to setup. Keep both Compose files in sync with this list.
pub(super) const WORKER_PORTS: [u16; 4] = [5784, 5786, 5787, 5788];

/// Return the first Compose endpoint for the supplied IP or reject a non-private address.
pub(crate) fn published_address(ip: Ipv4Addr) -> Result<SocketAddrV4> {
    let addr = SocketAddrV4::new(ip, WORKER_PORTS[0]);
    validate(addr)?;
    Ok(addr)
}

impl Computers {
    /// Return a pairing manager with the supplied data directory, optional prior worker
    /// and optional endpoint published by Compose. No network access until enrollment.
    pub(crate) fn new(
        root: PathBuf,
        worker: Option<Link>,
        published: Option<SocketAddrV4>,
    ) -> Self {
        Self {
            root: root.clone(),
            published,
            state: Arc::new(Mutex::new(State {
                workers: worker.into_iter().map(|w| (root.clone(), w)).collect(),
                ..Default::default()
            })),
        }
    }
    /// Add an online, idle worker with a new identity to a test registry.
    /// Return its ID without opening a listener. No recoverable errors.
    #[cfg(test)]
    pub(crate) fn add_ready_worker(&self) -> Uuid {
        let id = Uuid::new_v4();
        self.add_worker(Link::reported(id, true, 30, false));
        id
    }

    /// Add a specific simulated worker to a test registry without opening a listener.
    #[cfg(test)]
    pub(crate) fn add_worker(&self, worker: Link) {
        self.state.lock().unwrap().workers.push((PathBuf::new(), worker));
    }

    /// Reopen the original pairing and additional listeners under root.
    /// Return the registry, or fail if a saved identity cannot be restored.
    pub(crate) async fn restore(root: PathBuf, published: Option<SocketAddrV4>) -> Result<Self> {
        let extra = root.join("paired-workers");
        let mut dirs = vec![];
        if extra.try_exists()? {
            ensure!(!extra.is_symlink(), "Unexpected pairing folder");
            for entry in std::fs::read_dir(&extra)? {
                let entry = entry?;
                ensure!(
                    entry.file_type()?.is_dir(),
                    "Unexpected item in pairing folder"
                );
                if !entry.path().join("manager-link.json").try_exists()? {
                    continue;
                }
                let id = Uuid::parse_str(&entry.file_name().to_string_lossy())?;
                dirs.push((id, entry.path()));
            }
            dirs.sort();
        }
        let original = Link::open(&root, published).await?;
        let registry = Self::new(root, original, published);
        for (id, dir) in dirs {
            let worker = Link::open(&dir, published)
                .await?
                .context("Missing saved pairing")?;
            ensure!(
                worker.id == id && registry.find(id).is_none(),
                "Saved pairing identity mismatch"
            );
            registry.state.lock().unwrap().workers.push((dir, worker));
        }
        Ok(registry)
    }
    /// Return all saved workers in display order, including offline computers.
    pub(crate) fn workers(&self) -> Vec<Link> {
        self.state
            .lock()
            .unwrap()
            .workers
            .iter()
            .map(|(_, w)| w.clone())
            .collect()
    }
    /// Look up an exact pairing. Return None after removal, without falling back.
    pub(crate) fn find(&self, id: Uuid) -> Option<Link> {
        self.state
            .lock()
            .unwrap()
            .workers
            .iter()
            .find(|(_, w)| w.id == id)
            .map(|(_, w)| w.clone())
    }
    /// Return the first pairing for display on projects without a selection.
    #[cfg(test)]
    pub(crate) fn worker(&self) -> Option<Link> {
        self.state
            .lock()
            .unwrap()
            .workers
            .first()
            .map(|(_, w)| w.clone())
    }
    /// Return invitation details only for the authenticated local dashboard.
    pub(crate) fn status(&self) -> Value {
        let state = self.state.lock().unwrap();
        if let Some(p) = &state.pending {
            return json!({"discoverable":p.discoverable,"id":p.id,"address":p.address,"name":p.name,"code":p.code,"remaining":p.deadline.saturating_duration_since(Instant::now()).as_secs(),"failed":p.failed,"candidate":p.candidate,"committing":p.committing});
        }
        json!({"message":state.message})
    }
    /// List private interfaces available for an explicit invitation. No network traffic.
    pub(crate) fn networks(&self) -> Vec<Ipv4Addr> {
        self.published
            .map_or_else(addresses, |addr| vec![*addr.ip()])
    }
    /// Start a single five-minute invitation on a chosen local interface. Fail if another invitation is open or
    /// the address cannot be used. The dashboard stays on loopback.
    pub(crate) async fn begin(&self, name: String, ip: Option<Ipv4Addr>) -> Result<()> {
        let available = self.networks();
        let ip = ip
            .or_else(|| available.first().copied())
            .context("Join a private network first.")?;
        ensure!(
            available.contains(&ip),
            "Choose an available local network."
        );
        self.listen(name, ip, LIFETIME).await
    }
    async fn listen(&self, name: String, ip: Ipv4Addr, lifetime: Duration) -> Result<()> {
        ensure!(name_ok(&name), "Enter a short computer name.");
        let listener = if self.published.is_some() {
            // A paired worker keeps its listener even when offline. Binding reserves
            // a free port atomically and lets us reuse ports after removal.
            let mut free = None;
            for port in WORKER_PORTS {
                match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
                    Ok(listener) => {
                        free = Some(listener);
                        break;
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => continue,
                    Err(error) => return Err(error.into()),
                }
            }
            free.context("All four worker ports are in use. Remove a computer to pair another.")?
        } else {
            TcpListener::bind((ip, 0)).await?
        };
        let address = SocketAddrV4::new(ip, listener.local_addr()?.port());
        validate(address)?;
        let beacon = if self.published.is_some() || ip.is_loopback() {
            None
        } else {
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY))
                .await
                .ok()
        };
        let mut state = self.state.lock().unwrap();
        ensure!(state.pending.is_none(), "An invitation is already open.");
        let deadline = Instant::now() + lifetime;
        let code = format!("{:08}", OsRng.gen_range(0..100_000_000u32));
        state.message = None;
        state.pending = Some(Pending {
            discoverable: beacon.is_some(),
            code: code.clone(),
            address,
            name: name.clone(),
            deadline,
            failed: 0,
            id: Uuid::new_v4(),
            candidate: None,
            approval: None,
            task: None,
            committing: false,
        });
        let computers = self.clone();
        let beacon_name = name.clone();
        let task = tokio::spawn(async move {
            let broadcast = async {
                if let Some(socket) = beacon {
                    advertise(socket, address, beacon_name).await;
                }
                std::future::pending::<()>().await
            };
            let result = tokio::select! {
                _=broadcast=>unreachable!(),
                r=tokio::time::timeout_at(deadline,computers.accept(listener,address,&code,name))=>r
            };
            let mut state = computers.state.lock().unwrap();
            if !state
                .pending
                .as_ref()
                .is_some_and(|p| p.address == address && p.code == code)
            {
                return;
            }
            state.pending = None;
            state.message = match result {
                Err(_) => Some("The code expired. Create a new code to try again.".into()),
                Ok(Err(_)) => {
                    Some("Couldn’t finish pairing. Check the other computer and retry.".into())
                }
                Ok(Ok(())) => None,
            };
        });
        state.pending.as_mut().unwrap().task = Some(task.abort_handle());
        Ok(())
    }
    async fn accept(
        &self,
        listener: TcpListener,
        address: SocketAddrV4,
        code: &str,
        name: String,
    ) -> Result<()> {
        for attempt in 1..=ATTEMPTS {
            let (mut stream, _) = listener.accept().await?;
            let handshake = async {
                let cipher = exchange(&mut stream, code, true).await?;
                let bytes: Vec<u8> = receive(&mut stream).await?;
                let hello: Hello = open(&cipher, 1, &bytes)?;
                ensure!(name_ok(&hello.name), "Unexpected computer name");
                Ok::<_, anyhow::Error>((cipher, hello))
            };
            let Ok(Ok((cipher, hello))) = timeout(Duration::from_secs(6), handshake).await else {
                let mut state = self.state.lock().unwrap();
                let p = state.pending.as_mut().context("Cancelled")?;
                ensure!(p.code == code && p.address == address, "Cancelled");
                p.failed = attempt;
                continue;
            };
            let (tx, rx) = oneshot::channel();
            {
                let mut state = self.state.lock().unwrap();
                let p = state.pending.as_mut().context("Cancelled")?;
                ensure!(p.code == code && p.address == address, "Cancelled");
                p.candidate = Some(hello.name.clone());
                p.approval = Some(tx);
            }
            tokio::select! {
                r=rx=>r?,
                _=stream.read_u8()=>bail!("The other computer disconnected"),
            }
            drop(listener);
            let key = rcgen::generate_simple_self_signed(vec!["manager.invalid".into()])?;
            let welcome = Welcome {
                name,
                certificate: key.cert.der().to_vec(),
                id: Uuid::new_v4(),
            };
            let identity = Identity {
                id: welcome.id,
                address,
                name: hello.name,
                certificate: welcome.certificate.clone(),
                private: key.signing_key.serialize_der(),
                peer: hello.certificate,
            };
            identity.server()?;
            let dir = if self.root.join("manager-link.json").try_exists()? {
                let extra = self.root.join("paired-workers");
                std::fs::create_dir_all(&extra)?;
                ensure!(!extra.is_symlink(), "Unexpected pairing folder");
                let dir = extra.join(identity.id.to_string());
                std::fs::create_dir(&dir)?;
                dir
            } else {
                self.root.clone()
            };
            let file = dir.join("manager-link.json");
            create(&file, &serde_json::to_vec(&identity)?)?;
            let worker = match Link::open(&dir, self.published).await {
                Ok(Some(w)) => w,
                result => {
                    std::fs::remove_file(file)?;
                    return Err(result
                        .err()
                        .unwrap_or_else(|| anyhow!("Missing computer identity")));
                }
            };
            self.state.lock().unwrap().workers.push((dir, worker));
            send(&mut stream, &seal(&cipher, 2, &welcome)?).await?;
            return Ok(());
        }
        bail!("Too many attempts")
    }
    /// Confirm exactly the computer shown in this invitation. Reject stale actions.
    pub(crate) fn confirm(&self, id: Uuid, name: &str) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let p = state.pending.as_mut().context("Create a new code.")?;
        ensure!(
            p.id == id && p.deadline > Instant::now() && p.candidate.as_deref() == Some(name),
            "Check the computer name."
        );
        p.approval
            .take()
            .context("Already confirmed.")?
            .send(())
            .map_err(|_| anyhow!("The computer disconnected."))?;
        p.committing = true;
        Ok(())
    }
    /// Cancel the current invitation and close its sockets. Fail during final registration.
    pub(crate) fn cancel(&self) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        ensure!(
            !state.pending.as_ref().is_some_and(|p| p.committing),
            "Finishing setup."
        );
        if let Some(p) = state.pending.take()
            && let Some(task) = p.task
        {
            task.abort()
        }
        state.message = None;
        Ok(())
    }
    /// Revoke the named identity while idle. The caller must serialize with job reservations.
    pub(crate) fn remove(&self, id: Uuid) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        let index = state
            .workers
            .iter()
            .position(|(_, worker)| worker.id == id)
            .context("Check the selected computer.")?;
        let (dir, worker) = &state.workers[index];
        std::fs::remove_file(dir.join("manager-link.json"))?;
        worker.stop();
        if dir != &self.root {
            let _ = std::fs::remove_dir(dir);
            let _ = std::fs::remove_dir(self.root.join("paired-workers"));
        }
        state.workers.remove(index);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn discovery_returns_deduped_managers_with_names() {
        let worker = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let source = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let destination = worker.local_addr().unwrap();
        let port = source.local_addr().unwrap().port();
        for reply in [0u16, 5784, 5784] {
            source
                .send_to(&reply.to_be_bytes(), destination)
                .await
                .unwrap();
        }
        assert_eq!(
            collect_replies(&worker, port).await.unwrap(),
            vec![DiscoveredManager {
                name: "127.0.0.1".into(),
                address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 5784),
            }]
        );
        for payload in [
            json!({"port": 5784, "name": "Studio Mac"}),
            json!({"port": 5786, "name": "Build Mac"}),
            json!({"port": 5784, "name": "Studio Mac"}),
        ] {
            source
                .send_to(&serde_json::to_vec(&payload).unwrap(), destination)
                .await
                .unwrap();
        }
        assert_eq!(
            collect_replies(&worker, port).await.unwrap(),
            vec![
                DiscoveredManager {
                    name: "Build Mac".into(),
                    address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 5786),
                },
                DiscoveredManager {
                    name: "Studio Mac".into(),
                    address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, 5784),
                },
            ]
        );
    }

    struct Trial(PathBuf);
    impl Drop for Trial {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    async fn trial(duration: Duration) -> (Trial, Computers, SocketAddrV4, String) {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(dir.join("worker")).unwrap();
        let computers = Computers::new(dir.clone(), None, None);
        computers
            .listen("Manager".into(), Ipv4Addr::LOCALHOST, duration)
            .await
            .unwrap();
        let state = computers.status();
        (
            Trial(dir),
            computers,
            state["address"].as_str().unwrap().parse().unwrap(),
            state["code"].as_str().unwrap().to_owned(),
        )
    }
    fn request(address: SocketAddrV4, code: &str) -> Join {
        Join {
            name: "Test computer".into(),
            address: Some(address),
            code: code.to_owned(),
        }
    }
    async fn wait_for(predicate: impl Fn() -> bool) {
        timeout(Duration::from_secs(4), async {
            while !predicate() {
                sleep(Duration::from_millis(10)).await
            }
        })
        .await
        .unwrap();
    }
    #[test]
    fn manual_checks_share_only_explicitly_allowed_ready_workers() {
        use crate::{Scenario, Target, placement::Allowed};
        let mut a = crate::tests::fixture();
        a.manager_only = true;
        let add = |online, space, busy| {
            let id = Uuid::new_v4();
            a.computers
                .state
                .lock()
                .unwrap()
                .workers
                .push((PathBuf::new(), Link::reported(id, online, space, busy)));
            id
        };
        let first = add(true, 30, false);
        let second = add(true, 30, false);
        let unapproved = add(true, 30, false);
        let offline = add(false, 30, false);
        let full = add(true, 1, false);
        let busy = add(true, 30, true);
        let choice = Allowed {
            local: false,
            worker: Some(first),
        };
        a.set_allowed(choice).unwrap();
        let mut b = a.clone();
        b.project = "other/project".into();
        b.set_allowed(choice).unwrap();
        assert!(a.change_manual(first, offline, true).is_err());
        assert!(a.change_manual(unapproved, second, true).is_err());
        for id in [second, full, busy] {
            a.change_manual(first, id, true).unwrap();
        }
        assert!(a.change_manual(first, second, true).is_err());
        assert!(a.require_target(&Target::Worker(second)).is_err());
        assert!(a.require_target(&Target::Available(first)).is_err());
        assert!(
            a.reserve(Scenario::Check, Target::Available(second), None)
                .is_err()
        );
        assert!(
            b.reserve(Scenario::Check, Target::Worker(second), None)
                .is_err()
        );
        let run = || a.reserve(Scenario::Project, Target::Available(first), None);
        assert_eq!(run().unwrap().0.worker_id, Some(first));
        a.set_paused(&second.to_string(), true).unwrap();
        assert!(run().is_err());
        a.set_paused(&second.to_string(), false).unwrap();
        assert!(
            b.reserve(Scenario::Project, Target::Available(first), None)
                .is_err()
        );
        assert_eq!(run().unwrap().0.worker_id, Some(second));
        assert!(run().is_err());
        assert!(a.change_manual(first, second, false).is_err());
        assert_eq!(a.jobs().unwrap().len(), 2);
    }

    #[test]
    fn two_projects_reserve_only_their_own_worker_and_can_run_together() {
        use crate::{Scenario, Target, placement::Allowed};
        let a = crate::tests::fixture();
        let first = Uuid::new_v4();
        let second = Uuid::new_v4();
        for id in [first, second] {
            a.computers
                .state
                .lock()
                .unwrap()
                .workers
                .push((PathBuf::new(), Link::reported(id, true, 30, false)));
        }
        let mut b = a.clone();
        b.project = "other/project".into();
        let choice = |id| Allowed {
            local: false,
            worker: Some(id),
        };
        a.set_allowed(choice(first)).unwrap();
        assert!(b.start(Scenario::Check, true).is_err());
        b.set_allowed(choice(second)).unwrap();
        assert!(
            a.reserve(Scenario::Project, Target::Worker(second), None)
                .is_err()
        );
        assert!(
            b.reserve(Scenario::Project, Target::Worker(first), None)
                .is_err()
        );
        let (j, _) = a.start(Scenario::Check, true).unwrap();
        let (other, _) = b.start(Scenario::Check, true).unwrap();
        assert_eq!(j.worker_id, Some(first));
        assert_eq!(other.worker_id, Some(second));
        assert_eq!(a.occupancy().unwrap().len(), 2);
        assert!(a.set_allowed(choice(second)).is_err());
        assert!(a.start(Scenario::Check, true).is_err());
        assert!(b.start(Scenario::Check, true).is_err());
        assert_eq!(b.allowed().unwrap(), choice(second));
    }

    #[tokio::test]
    async fn pairing_needs_confirmation_and_can_be_revoked() {
        let (dir, c, addr, code) = trial(LIFETIME).await;
        let child = dir.0.join("worker");
        let req = request(addr, &code);
        let path = child.clone();
        let join = tokio::spawn(async move { enroll(&path, req).await });
        wait_for(|| c.status()["candidate"] == "Test computer").await;
        assert!(!child.join("worker-link.json").exists());
        let id: Uuid = serde_json::from_value(c.status()["id"].clone()).unwrap();
        assert!(c.confirm(Uuid::new_v4(), "Test computer").is_err());
        assert!(c.confirm(id, "Another computer").is_err());
        c.confirm(id, "Test computer").unwrap();
        assert!(c.confirm(id, "Test computer").is_err());
        assert_eq!(join.await.unwrap().unwrap(), "Manager");
        let read =
            |p: &Path| serde_json::from_slice::<Identity>(&std::fs::read(p).unwrap()).unwrap();
        let manager = read(&dir.0.join("manager-link.json"));
        let worker = read(&child.join("worker-link.json"));
        assert_eq!(manager.certificate, worker.peer);
        assert_eq!(worker.certificate, manager.peer);
        assert_ne!(worker.private, manager.private);
        assert_eq!(worker.id, manager.id);
        assert!(enroll(&child, request(addr, &code)).await.is_err());
        let agent = tokio::spawn(async move { super::super::agent(&child, "unused").await });
        wait_for(|| c.worker().is_some_and(|w| w.online())).await;
        let old = c.worker().unwrap().assignment().unwrap();
        c.remove(worker.id).unwrap();
        wait_for(|| !old.connected()).await;
        assert!(!dir.0.join("manager-link.json").exists());
        assert!(c.worker().is_none());
        agent.abort();
    }
    #[tokio::test]
    async fn wrong_codes_exhaust_invitation() {
        let (dir, c, addr, code) = trial(LIFETIME).await;
        let wrong = if code == "00000000" {
            "99999999"
        } else {
            "00000000"
        };
        for _ in 0..ATTEMPTS {
            assert!(
                enroll(&dir.0.join("worker"), request(addr, wrong))
                    .await
                    .is_err()
            );
        }
        wait_for(|| c.status()["message"].is_string()).await;
        assert!(!dir.0.join("manager-link.json").exists());
        assert!(
            enroll(&dir.0.join("worker"), request(addr, &code))
                .await
                .is_err()
        );
    }
    #[tokio::test]
    async fn expired_or_cancelled_code_does_not_admit_a_worker() {
        let (dir, c, addr, code) = trial(Duration::from_millis(80)).await;
        wait_for(|| c.status()["message"].is_string()).await;
        assert!(
            enroll(&dir.0.join("worker"), request(addr, &code))
                .await
                .is_err()
        );
        c.listen("Manager".into(), Ipv4Addr::LOCALHOST, LIFETIME)
            .await
            .unwrap();
        c.cancel().unwrap();
        assert!(c.status()["code"].is_null());
    }
}
