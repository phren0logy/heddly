//! Tailscale owns peer identity. Heddly owns document scope, reconciliation
//! and the SQLite commit boundary. No live database is sent over the wire.
mod changes;

use crate::{
    Library,
    store::replication::{FRAME, Replica},
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use std::{
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::Arc,
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tailnet_sync::{Device, Network, Policy, Session};
use uuid::Uuid;

#[derive(clap::Args)]
pub struct Options {
    /// Shared, non-secret collection UUID. Required for custom databases.
    #[arg(long)]
    collection: Option<Uuid>,
    #[arg(long,default_value_t=49373,value_parser=clap::value_parser!(u16).range(1024..))]
    port: u16,
    #[command(subcommand)]
    command: Option<Action>,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Show the local policy without contacting other devices.
    Status,
    /// List eligible tailnet devices, including excluded ones.
    Devices,
    On,
    Off,
    /// Block incoming and outgoing sessions for a stable Tailscale node ID.
    Exclude {
        node: String,
    },
    Include {
        node: String,
    },
    /// Exchange changes once with a specific device.
    Now {
        node: String,
    },
    /// Accept one connection from a specific peer (for isolated diagnostics).
    Listen {
        node: String,
    },
    /// Follow local changes and reconcile eligible peers until stopped.
    Run {
        /// Restrict both directions to one stable device ID.
        #[arg(long)]
        peer: Option<String>,
    },
}

#[derive(Clone)]
struct Config {
    db: PathBuf,
    policy: PathBuf,
    app: String,
    collection: String,
    port: u16,
}

pub fn policy_path(path: &Path) -> PathBuf {
    let mut file = path.as_os_str().to_owned();
    file.push(".sync.json");
    file.into()
}

pub fn set_enabled(path: &Path, enabled: bool) -> Result<()> {
    Policy::update(&policy_path(path), |p| {
        p.enabled = enabled;
        Ok(())
    })
}

impl Options {
    pub fn run(self, path: &Path, default: bool) -> Result<()> {
        let path = std::path::absolute(path)?;
        let policy = policy_path(&path);
        let action = self.command.unwrap_or(Action::Status);
        match action {
            Action::Status => (),
            Action::On | Action::Off => set_enabled(&path, matches!(action, Action::On))?,
            Action::Exclude { node } => Policy::update(&policy, |p| {
                p.excluded.insert(node);
                Ok(())
            })?,
            Action::Include { node } => Policy::update(&policy, |p| {
                p.excluded.remove(&node);
                Ok(())
            })?,
            Action::Devices => {
                let p = Policy::load(&policy)?;
                let net = tailnet_sync::discover()?;
                ensure!(
                    p.tailnet.as_ref().is_none_or(|t| t == &net.tailnet),
                    "tailnet changed"
                );
                for d in net.peers {
                    println!(
                        "{}",
                        json!({"name":d.name,"id":d.id,"online":d.online,"excluded":p.excluded.contains(&d.id),"last_sync":p.last_sync.get(&d.id)})
                    );
                }
                return Ok(());
            }
            _ => {
                let app = match (default, self.collection) {
                    (true, None) => "heddly/1/default".into(),
                    (false, Some(id)) => format!("heddly/1/{id}"),
                    _ => bail!(
                        "use --collection UUID only with an explicit --db or HEDDLY_DB; custom databases require it"
                    ),
                };
                let config = Config {
                    db: path,
                    policy,
                    collection: app.clone(),
                    app: app.replacen("heddly/1/", "heddly/2/", 1),
                    port: self.port,
                };
                if let Action::Run { peer } = action {
                    return config.run(peer);
                }
                let net = config.network()?;
                let client = matches!(action, Action::Now { .. });
                let session = match action {
                    Action::Now { node } => config.connect(&net, device(&net, &node)?)?,
                    Action::Listen { node } => {
                        let d = device(&net, &node)?;
                        ensure!(
                            Policy::load(&config.policy)?.allows(&net.tailnet, &node),
                            "device excluded"
                        );
                        let listener = tailnet_sync::listen(&net, config.port)?;
                        listener.set_nonblocking(true)?;
                        println!("listening");
                        let deadline = Instant::now() + Duration::from_secs(60);
                        loop {
                            ensure!(Instant::now() < deadline, "listener timed out");
                            ensure!(
                                Policy::load(&config.policy)?.allows(&net.tailnet, &node),
                                "sync paused"
                            );
                            if let Some(stream) = accept(&listener)? {
                                ensure!(stream.peer_addr()?.ip() == d.ip, "unexpected device");
                                break Session::accept(stream, &net, &config.app, &config.policy)?;
                            }
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                    _ => unreachable!(),
                };
                let applied = config.exchange(session, client)?;
                println!("{}", json!({"applied":applied}));
                return Ok(());
            }
        }
        println!("{}", serde_json::to_string(&Policy::load(&policy)?)?);
        Ok(())
    }
}

fn accept(listener: &TcpListener) -> Result<Option<TcpStream>> {
    match listener.accept() {
        Ok((s, _)) => {
            #[cfg(windows)]
            changes::detach(&s)?;
            s.set_nonblocking(false)?;
            Ok(Some(s))
        }
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn device<'a>(net: &'a Network, id: &str) -> Result<&'a Device> {
    net.peers
        .iter()
        .find(|d| d.id == id)
        .context("unknown or ineligible Tailscale device")
}

impl Config {
    fn network(&self) -> Result<Network> {
        ensure!(Policy::load(&self.policy)?.enabled, "sync disabled");
        let mut db = Library::open(&self.db)?;
        let net = tailnet_sync::discover()?;
        Policy::update(&self.policy, |p| {
            p.pin(&net.tailnet)?;
            db.bind_sync(&net.tailnet, &self.collection)
        })?;
        Ok(net)
    }
    fn connect(&self, net: &Network, peer: &Device) -> Result<Session> {
        Session::connect(net, peer, self.port, &self.app, &self.policy)
    }
    fn exchange(&self, mut stream: Session, client: bool) -> Result<usize> {
        let mut db = Library::open(&self.db)?;
        let mut replica = db.snapshot(stream.tailnet(), &self.collection)?;
        stream.send(replica.writer().as_bytes())?;
        let writer = stream.receive()?;
        ensure!(
            Uuid::try_parse_ascii(&writer)?.to_string() != replica.writer(),
            "duplicate library writer"
        );
        reconcile(&mut stream, &mut replica, client)?;
        let heads = replica.heads()?;
        stream.send(&heads)?;
        ensure!(stream.receive()? == heads, "heads disagree");
        stream.check()?;
        let count = db.integrate(replica)?;
        // A disconnect after commit is safe. The next session reconciles
        // from the durable heads, even if its acknowledgment was lost.
        stream.send(b"committed")?;
        ensure!(
            stream.receive()? == b"committed",
            "unconfirmed remote commit"
        );
        Policy::update(&self.policy, |p| {
            ensure!(p.allows(stream.tailnet(), &stream.peer().id), "sync paused");
            p.last_sync.insert(
                stream.peer().id.clone(),
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs(),
            );
            Ok(())
        })?;
        Ok(count)
    }
}

// A turn is a sequence of full frames terminated by one short frame.
// Only one side writes a large message at a time, avoiding socket deadlock.
fn send(stream: &mut Session, replica: &mut Replica) -> Result<bool> {
    let data = replica.generate()?;
    for part in data.chunks(FRAME) {
        stream.send(part)?;
    }
    if data.len() % FRAME == 0 {
        stream.send(&[])?;
    }
    Ok(data.is_empty())
}
fn receive(stream: &mut Session, replica: &mut Replica) -> Result<bool> {
    let mut data = Vec::new();
    loop {
        let part = stream.receive()?;
        ensure!(
            part.len() <= FRAME && data.len() + part.len() <= 16 * FRAME,
            "oversized turn"
        );
        data.extend(&part);
        if part.len() < FRAME {
            break;
        }
    }
    replica.apply(&data)?;
    Ok(data.is_empty())
}
fn reconcile(stream: &mut Session, replica: &mut Replica, client: bool) -> Result<()> {
    for _ in 0..16 {
        let (sent, received) = if client {
            (send(stream, replica)?, receive(stream, replica)?)
        } else {
            let received = receive(stream, replica)?;
            (send(stream, replica)?, received)
        };
        if sent && received {
            return Ok(());
        }
    }
    bail!("sync did not converge")
}

// After a confirmed exchange, let the lower device ID initiate the next
// idle check. The other end retries if that check never arrives (for
// example, when network policy only allows connections in one direction).
fn defer_idle_check(local: &str, peer: &str, last: Option<u64>, now: u64) -> bool {
    local > peer
        && last
            .and_then(|t| now.checked_sub(t))
            .is_some_and(|age| age < 90)
}

impl Config {
    fn run(self, peer: Option<String>) -> Result<()> {
        let mut watch = changes::Watch::new(&self.db)?;
        let db = Library::open(&self.db)?;
        let mut version = db.data_version()?;
        let mut policy = Policy::load(&self.policy)?;
        let mut active: Option<(TcpListener, Arc<Network>)> = None;
        let mut inbound: Vec<thread::JoinHandle<()>> = Vec::new();
        let mut outbound: Option<thread::JoinHandle<()>> = None;
        let mut due = Instant::now();
        let mut changed = true;
        let mut recheck: Option<Instant> = None;
        loop {
            inbound.retain(|job| !job.is_finished());
            if Instant::now() >= due {
                due = Instant::now() + Duration::from_secs(60);
                if policy.enabled {
                    match self.network() {
                        Err(e) => {
                            active = None;
                            eprintln!("sync paused: {e}");
                        }
                        Ok(net) => {
                            if active.as_ref().is_some_and(|(_, old)| {
                                old.me != net.me || old.tailnet != net.tailnet
                            }) {
                                active = None;
                            }
                            let idle = !changed && active.is_some();
                            let listener = match active.take() {
                                Some((listener, _)) => listener,
                                None => {
                                    let listener = tailnet_sync::listen(&net, self.port)?;
                                    listener.set_nonblocking(true)?;
                                    #[cfg(windows)]
                                    watch.listen(&listener)?;
                                    listener
                                }
                            };
                            let net = Arc::new(net);
                            active = Some((listener, net.clone()));
                            if outbound.as_ref().is_none_or(|job| job.is_finished()) {
                                let config = self.clone();
                                let only = peer.clone();
                                changed = false;
                                outbound = Some(thread::spawn(move || {
                                    let now = SystemTime::now()
                                        .duration_since(UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_secs();
                                    for device in &net.peers {
                                        if !device.online
                                            || only.as_ref().is_some_and(|id| id != &device.id)
                                        {
                                            continue;
                                        }
                                        if !Policy::load(&config.policy).is_ok_and(|p| {
                                            p.allows(&net.tailnet, &device.id)
                                                && !(idle
                                                    && defer_idle_check(
                                                        &net.me.id,
                                                        &device.id,
                                                        p.last_sync.get(&device.id).copied(),
                                                        now,
                                                    ))
                                        }) {
                                            continue;
                                        }
                                        if let Ok(session) = config.connect(&net, device)
                                            && let Err(e) = config.exchange(session, true)
                                        {
                                            eprintln!("sync interrupted: {e}");
                                        }
                                    }
                                }));
                            } else {
                                due = Instant::now() + Duration::from_secs(2);
                            }
                        }
                    }
                }
            }
            let wake = recheck.map_or(due, |t| t.min(due));
            if watch.wait(
                active.as_ref().map(|(listener, _)| listener),
                wake.saturating_duration_since(Instant::now()),
            )? {
                let next = Policy::load(&self.policy)?;
                if next.enabled != policy.enabled
                    || next.excluded != policy.excluded
                    || next.tailnet != policy.tailnet
                {
                    if !next.enabled {
                        active = None;
                    }
                    changed = true;
                    due = Instant::now();
                }
                policy = next;
                // A WAL write can wake us before SQLite publishes the commit.
                // Coalesce the burst and read again even if the writer stays open.
                recheck.get_or_insert_with(|| Instant::now() + Duration::from_millis(100));
            }
            if recheck.is_some_and(|t| t <= Instant::now()) {
                recheck = None;
                let current = db.data_version()?;
                if version != current {
                    changed = true;
                    version = current;
                    due = due.min(Instant::now() + Duration::from_millis(350));
                }
            }
            if let Some((listener, net)) = &active
                && let Some(stream) = accept(listener)?
            {
                let ip = stream.peer_addr()?.ip();
                if inbound.len() >= 4
                    || !net.peers.iter().any(|d| {
                        d.ip == ip
                            && peer.as_ref().is_none_or(|id| id == &d.id)
                            && policy.allows(&net.tailnet, &d.id)
                    })
                {
                    continue;
                }
                let config = self.clone();
                let net = net.clone();
                inbound.push(thread::spawn(move || {
                    if let Ok(session) = Session::accept(stream, &net, &config.app, &config.policy)
                        && let Err(e) = config.exchange(session, false)
                    {
                        eprintln!("sync interrupted: {e}");
                    }
                }));
            }
        }
    }
}

#[test]
fn only_one_idle_initiator_after_recent_sync() {
    assert!(defer_idle_check("b", "a", Some(40), 100));
    assert!(!defer_idle_check("a", "b", Some(40), 100));
    assert!(!defer_idle_check("b", "a", None, 100));
    assert!(!defer_idle_check("b", "a", Some(10), 100));
    assert!(!defer_idle_check("b", "a", Some(101), 100));
}
