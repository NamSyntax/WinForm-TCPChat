//! The invitation pins the ephemeral certificate. Standard rustls verification still runs.
use crate::room::{Action, Event, HOST, Input, QUEUE, Room, Secret};
use anyhow::{Context, Result, anyhow, bail, ensure};
use aws_lc_rs::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Semaphore, mpsc, watch},
    task::JoinSet,
    time::{Instant, interval, timeout},
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        ClientConfig, RootCertStore, ServerConfig,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName},
        version::TLS13,
    },
};

const DNS: &str = "nightwire.invalid";
const SETUP: Duration = Duration::from_secs(8);
const WRITE: Duration = Duration::from_secs(5);
const KEEPALIVE: Duration = Duration::from_secs(8);
const IDLE: Duration = Duration::from_secs(26);
const CLIENT_FRAME: usize = 4096;
const SERVER_FRAME: usize = 256 * 1024;

#[derive(Serialize, Deserialize)]
struct Hello {
    name: String,
    key: Secret,
}

#[derive(Serialize, Deserialize)]
enum Request {
    Action(Action),
    Beat,
}

pub struct Session {
    pub commands: mpsc::Sender<Action>,
    pub events: mpsc::Receiver<Event>,
}

pub struct Admin {
    pub address: SocketAddr,
    fingerprint: [u8; 32],
    key: watch::Receiver<Secret>,
    task: tokio::task::JoinHandle<()>,
}

impl Admin {
    pub fn invitation(&self) -> String {
        let mut data = self.fingerprint.to_vec();
        data.extend_from_slice(&*self.key.borrow());
        URL_SAFE_NO_PAD.encode(data)
    }
    pub async fn finish(self) {
        let _ = timeout(Duration::from_secs(2), self.task).await;
    }
}

#[derive(Clone)]
pub struct Ticket {
    pub address: SocketAddr,
    fingerprint: [u8; 32],
    key: Secret,
}

impl Ticket {
    pub fn parse(address: SocketAddr, code: &str) -> Result<Self> {
        let mut raw = [0u8; 48];
        let code = code.trim();
        ensure!(
            code.len() == 64 && URL_SAFE_NO_PAD.decode_slice(code, &mut raw) == Ok(48),
            "Expected the 64-character code shown by /invite. Paste it without the address."
        );
        let (fingerprint, key) = raw.split_at(32);
        Ok(Self {
            address,
            fingerprint: fingerprint.try_into()?,
            key: key.try_into()?,
        })
    }
}

pub fn new_secret() -> Result<Secret> {
    let mut bytes = [0u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| anyhow!("Could not obtain operating system randomness"))?;
    Ok(bytes)
}

async fn write_bytes(w: &mut (impl AsyncWrite + Unpin), body: &[u8]) -> Result<()> {
    timeout(WRITE, async {
        w.write_u32(body.len().try_into().context("Frame too large")?)
            .await?;
        w.write_all(body).await?;
        w.flush().await?;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("Peer stopped reading")?
}

async fn read_bytes(r: &mut (impl AsyncRead + Unpin), limit: usize) -> Result<Vec<u8>> {
    let len = r.read_u32().await? as usize;
    ensure!((1..=limit).contains(&len), "Invalid frame length");
    let mut bytes = vec![0; len];
    r.read_exact(&mut bytes).await?;
    Ok(bytes)
}

async fn write(w: &mut (impl AsyncWrite + Unpin), value: &impl Serialize) -> Result<()> {
    write_bytes(w, &serde_json::to_vec(value)?).await
}

async fn read<T: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin), limit: usize) -> Result<T> {
    let bytes = timeout(IDLE, read_bytes(r, limit))
        .await
        .context("Peer stopped responding")??;
    serde_json::from_slice(&bytes).map_err(|_| anyhow!("Unexpected protocol frame"))
}

pub async fn host(bind: SocketAddr, title: String, name: String) -> Result<(Session, Admin)> {
    ensure!(
        !bind.ip().is_unspecified() && !bind.ip().is_multicast(),
        "Choose a specific local IP. Use 127.0.0.1:0 for two terminals on this machine."
    );
    let listener = TcpListener::bind(bind).await.with_context(|| {
        format!("Cannot listen on {bind}. Choose a local IP and an unused port, or use port 0.")
    })?;
    let address = listener.local_addr()?;
    let rcgen::CertifiedKey { cert, key_pair } =
        rcgen::generate_simple_self_signed(vec![DNS.into()])?;
    let der = cert.der().clone();
    let fingerprint = digest(&SHA256, &der).as_ref().try_into()?;
    let config = ServerConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_protocol_versions(&[&TLS13])?
    .with_no_client_auth()
    .with_single_cert(
        vec![der.clone()],
        PrivatePkcs8KeyDer::from(key_pair.serialize_der()).into(),
    )?;
    let acceptor = TlsAcceptor::from(Arc::new(config));
    let (secret, key) = watch::channel(new_secret()?);
    let (feed, events) = mpsc::channel(QUEUE);
    let (commands, mut local) = mpsc::channel(QUEUE);
    let mut room = Room::new(title, name, feed, secret);
    let task = tokio::spawn(async move {
        let slots = Arc::new(Semaphore::new(32));
        let (tx, mut input) = mpsc::channel(128);
        let mut tasks = JoinSet::new();
        let mut id = 0;
        let mut retry_at = None;
        let mut backoff = Duration::from_millis(50);
        loop {
            let action = tokio::select! {
                cmd = local.recv() => match cmd {
                    Some(a) => Input::Do(HOST, a),
                    None => break,
                },
                Some(change) = input.recv() => change,
                Some(_) = tasks.join_next() => continue,
                socket = async {
                    if let Some(deadline) = retry_at {
                        tokio::time::sleep_until(deadline).await;
                    }
                    listener.accept().await
                } => {
                    // A failed accept belongs to the new connection. Keep existing sessions live.
                    let Ok((socket, _)) = socket else {
                        retry_at = Some(Instant::now() + backoff);
                        backoff = (backoff * 2).min(Duration::from_secs(2));
                        continue;
                    };
                    retry_at = None;
                    backoff = Duration::from_millis(50);
                    let Ok(permit) = slots.clone().try_acquire_owned() else { continue };
                    id += 1;
                    let (tx, der, tls) = (tx.clone(), der.clone(), acceptor.clone());
                    tasks.spawn(async move {
                        let _permit = permit;
                        let _ = peer(socket, tls, der, id, &tx).await;
                        let _ = tx.send(Input::Leave(id)).await;
                    });
                    continue;
                }
            };
            if !room.process(action) {
                break;
            }
        }
        drop(listener);
        drop(input);
        room.close();
        let _ = timeout(Duration::from_secs(1), async {
            while tasks.join_next().await.is_some() {}
        })
        .await;
    });
    Ok((
        Session { commands, events },
        Admin {
            address,
            fingerprint,
            key,
            task,
        },
    ))
}

async fn peer(
    mut tcp: TcpStream,
    tls: TlsAcceptor,
    cert: CertificateDer<'static>,
    id: u64,
    tx: &mpsc::Sender<Input>,
) -> Result<()> {
    tcp.set_nodelay(true)?;
    let (stream, hello) = timeout(SETUP, async {
        write_bytes(&mut tcp, &cert).await?;
        let mut stream = tls.accept(tcp).await?;
        let hello: Hello = read(&mut stream, CLIENT_FRAME).await?;
        Ok::<_, anyhow::Error>((stream, hello))
    })
    .await??;
    let (feed, mut events) = mpsc::channel(QUEUE);
    tx.send(Input::Join {
        id,
        name: hello.name,
        key: hello.key,
        feed,
    })
    .await
    .map_err(|_| anyhow!("Host stopped"))?;
    let (mut r, mut w) = tokio::io::split(stream);
    let reader = async {
        let mut limit = Window::default();
        loop {
            let request = read::<Request>(&mut r, CLIENT_FRAME).await?;
            ensure!(limit.admit(), "Request limit exceeded");
            if let Request::Action(action) = request {
                tx.send(Input::Do(id, action))
                    .await
                    .map_err(|_| anyhow!("Room closed"))?;
            }
        }
    };
    let writer = async {
        let mut beat = interval(KEEPALIVE);
        beat.tick().await;
        loop {
            let event = tokio::select! {
                event = events.recv() => match event { Some(e) => e, None => break },
                _ = beat.tick() => Event::Ping,
            };
            write(&mut w, &event).await?;
            if matches!(event, Event::Closed(_)) {
                break;
            }
        }
        let _ = timeout(WRITE, w.shutdown()).await;
        Ok(())
    };
    // Never cancel a partial frame read just because an outgoing message is ready.
    tokio::select! { r = reader => r, w = writer => w }
}

struct Window {
    since: Instant,
    count: u32,
}
impl Default for Window {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            count: 0,
        }
    }
}
impl Window {
    fn admit(&mut self) -> bool {
        if self.since.elapsed() >= Duration::from_secs(5) {
            *self = Self::default();
        }
        self.count += 1;
        self.count <= 25
    }
}

pub async fn join(ticket: &Ticket, name: &str) -> Result<Session> {
    let (stream, first) = timeout(SETUP, async {
        let mut tcp = TcpStream::connect(ticket.address).await.context(
            "Cannot reach the host. Check the address, firewall and whether the room is still open."
        )?;
        tcp.set_nodelay(true)?;
        let cert = read_bytes(&mut tcp, 4096)
            .await
            .context("Host did not send a Nightwire certificate")?;
        ensure!(
            digest(&SHA256, &cert).as_ref() == ticket.fingerprint,
            "The code does not match this host. Confirm the address and request a new code."
        );
        let mut roots = RootCertStore::empty();
        roots.add(cert.into())?;
        let provider = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider();
        let config = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&TLS13])?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut stream = TlsConnector::from(Arc::new(config))
            .connect(ServerName::try_from(DNS)?, tcp)
            .await
            .context("TLS handshake failed")?;
        write(
            &mut stream,
            &Hello {
                name: name.into(),
                key: ticket.key,
            },
        )
        .await?;
        let first: Event = read(&mut stream, SERVER_FRAME)
            .await
            .context("Host closed before admitting this device")?;
        first.validate()?;
        match first {
            Event::Welcome(_) => Ok((stream, first)),
            Event::Closed(msg) => bail!("Join declined: {msg}"),
            _ => bail!("Unexpected welcome frame"),
        }
    })
    .await
    .context("No reply within 8 seconds. Check the host address and network.")??;
    let (feed, events) = mpsc::channel(QUEUE);
    feed.try_send(first)
        .map_err(|_| anyhow!("Could not initialize session"))?;
    let (commands, mut actions) = mpsc::channel(QUEUE);
    tokio::spawn(async move {
        let (mut r, mut w) = tokio::io::split(stream);
        let reader = async {
            loop {
                let event: Event = read(&mut r, SERVER_FRAME).await?;
                event.validate()?;
                match event {
                    Event::Ping => continue,
                    Event::Welcome(_) => bail!("Unexpected second welcome"),
                    _ => {}
                }
                let closed = matches!(event, Event::Closed(_));
                if feed.send(event).await.is_err() || closed {
                    break;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        let writer = async {
            let mut beat = interval(KEEPALIVE);
            beat.tick().await;
            loop {
                let req = tokio::select! {
                    cmd = actions.recv() => match cmd { Some(a) => Request::Action(a), None => break },
                    _ = beat.tick() => Request::Beat,
                };
                write(&mut w, &req).await?;
            }
            let _ = timeout(WRITE, w.shutdown()).await;
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! { _ = reader => {}, _ = writer => {} }
    });
    Ok(Session { commands, events })
}
