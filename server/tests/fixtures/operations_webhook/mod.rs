//! Owned loopback TLS fixture, sharing the existing public test certificate.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::Notify,
    task::JoinSet,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    },
};

pub struct Receiver {
    pub port: u16,
    pub received: Arc<AtomicUsize>,
    pub completed: Arc<AtomicUsize>,
    pub records: Arc<Mutex<Vec<serde_json::Value>>>,
    pub blocked: Arc<AtomicBool>,
    release: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
}
impl Receiver {
    pub async fn start(blocked: bool) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = Arc::new(AtomicUsize::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        let records = Arc::new(Mutex::new(Vec::new()));
        let blocked = Arc::new(AtomicBool::new(blocked));
        let release = Arc::new(Notify::new());
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(
                include_bytes!("../operations_tls/server.der").to_vec(),
            )],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                include_bytes!("../operations_tls/server-key.der").to_vec(),
            )),
        )
        .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(config));
        let count = received.clone();
        let done = completed.clone();
        let bodies = records.clone();
        let hold = blocked.clone();
        let gate = release.clone();
        let task = tokio::spawn(async move {
            let mut children = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((socket,_)) = accepted else {break}; let tls=acceptor.clone(); let count=count.clone(); let done=done.clone(); let bodies=bodies.clone(); let hold=hold.clone(); let gate=gate.clone();
                        children.spawn(async move {
                            let Ok(mut stream)=tls.accept(socket).await else{return}; let mut head=Vec::new();
                            while !head.ends_with(b"\r\n\r\n") { let Ok(byte)=stream.read_u8().await else{return}; head.push(byte); if head.len()>8192{return} }
                            let text=String::from_utf8(head).unwrap(); let length=text.lines().find_map(|line|line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|s|s.trim().parse::<usize>().ok())).unwrap(); assert!(length<=32768);
                            let mut bytes=vec![0;length];if stream.read_exact(&mut bytes).await.is_err(){return};let body=serde_json::from_slice(&bytes).unwrap();bodies.lock().unwrap().push(body);count.fetch_add(1,Ordering::SeqCst);
                            while hold.load(Ordering::Acquire) { let wait=gate.notified();tokio::pin!(wait);wait.as_mut().enable();if !hold.load(Ordering::Acquire){break} tokio::select!{_=wait=>{},_=stream.read_u8()=>return} }
                            if stream.write_all(b"HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.is_ok(){done.fetch_add(1,Ordering::SeqCst);}let _=stream.shutdown().await;
                        });
                    }
                    _=children.join_next(), if !children.is_empty()=>{}
                }
            }
        });
        Self {
            port,
            received,
            completed,
            records,
            blocked,
            release,
            task,
        }
    }
    pub fn allow(&self) {
        self.blocked.store(false, Ordering::Release);
        self.release.notify_waiters();
    }
    pub fn url(&self) -> String {
        format!("https://127.0.0.1:{}/synthetic-runtime-webhook", self.port)
    }
}
impl Drop for Receiver {
    fn drop(&mut self) {
        self.task.abort();
    }
}
