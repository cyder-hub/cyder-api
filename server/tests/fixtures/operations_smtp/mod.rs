//! Per-test loopback relay. TLS credentials are the public operations_tls
//! fixture; SMTP AUTH values are observed only inside these controlled tests.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::Duration,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer},
    },
};

pub const CA: &[u8] = include_bytes!("../operations_tls/ca.pem");
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Smtps,
    Starttls,
    MissingStarttls,
}
#[derive(Clone, Copy)]
pub struct Behavior {
    pub security: Security,
    pub auth_status: u16,
    pub rcpt_status: u16,
    pub data_status: u16,
    pub final_status: u16,
    pub drop_before_final: bool,
    pub close_after_final: bool,
    pub greeting_delay: Duration,
    pub final_delay: Duration,
}
impl Behavior {
    pub fn accepted(security: Security) -> Self {
        Self {
            security,
            auth_status: 235,
            rcpt_status: 250,
            data_status: 354,
            final_status: 250,
            drop_before_final: false,
            close_after_final: false,
            greeting_delay: Duration::ZERO,
            final_delay: Duration::ZERO,
        }
    }
}
#[derive(Default)]
pub struct Observed {
    pub plaintext_commands: Vec<String>,
    pub encrypted_commands: Vec<String>,
    pub messages: Vec<Vec<u8>>,
    pub auth_plain: Vec<Vec<u8>>,
    pub tls_handshakes: usize,
    pub completed: bool,
    pub peer_closed: bool,
}
pub struct Relay {
    pub port: u16,
    pub observed: Arc<Mutex<Observed>>,
    pub connections: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}
type Stream = Box<dyn StreamIo>;
trait StreamIo: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send> StreamIo for T {}
fn acceptor() -> TlsAcceptor {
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
    TlsAcceptor::from(Arc::new(config))
}
async fn reply(stream: &mut BufReader<Stream>, bytes: &[u8]) -> bool {
    stream.get_mut().write_all(bytes).await.is_ok() && stream.get_mut().flush().await.is_ok()
}
pub async fn start(behavior: Behavior) -> Relay {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let observed = Arc::new(Mutex::new(Observed::default()));
    let record = observed.clone();
    let connections = Arc::new(AtomicUsize::new(0));
    let count = connections.clone();
    let task = tokio::spawn(async move {
        let Ok((socket, _)) = listener.accept().await else {
            return;
        };
        count.fetch_add(1, Ordering::SeqCst);
        let mut encrypted = behavior.security == Security::Smtps;
        let stream: Stream = if encrypted {
            let Ok(stream) = acceptor().accept(socket).await else {
                return;
            };
            record.lock().unwrap().tls_handshakes += 1;
            Box::new(stream)
        } else {
            Box::new(socket)
        };
        let mut stream = BufReader::new(stream);
        tokio::time::sleep(behavior.greeting_delay).await;
        if !reply(&mut stream, b"220 local SMTP fixture\r\n").await {
            return;
        }
        loop {
            let mut line = String::new();
            let Ok(length) = stream.read_line(&mut line).await else {
                break;
            };
            if length == 0 || line.len() > 8192 {
                break;
            }
            let command = line.trim_end_matches(['\r', '\n']).to_owned();
            {
                let mut record = record.lock().unwrap();
                if encrypted {
                    record.encrypted_commands.push(command.clone());
                } else {
                    record.plaintext_commands.push(command.clone());
                }
            }
            if command.starts_with("EHLO ") {
                let response = if encrypted {
                    "250-local fixture\r\n250 AUTH PLAIN LOGIN\r\n"
                } else if behavior.security == Security::MissingStarttls {
                    "250-local fixture\r\n250 AUTH PLAIN LOGIN\r\n"
                } else {
                    "250-local fixture\r\n250 STARTTLS\r\n"
                };
                if !reply(&mut stream, response.as_bytes()).await {
                    break;
                }
            } else if command == "STARTTLS" {
                if !reply(&mut stream, b"220 ready for TLS\r\n").await {
                    break;
                }
                let Ok(tls) = acceptor().accept(stream.into_inner()).await else {
                    break;
                };
                encrypted = true;
                record.lock().unwrap().tls_handshakes += 1;
                stream = BufReader::new(Box::new(tls) as Stream);
            } else if let Some(value) = command.strip_prefix("AUTH PLAIN ") {
                use base64::Engine;
                let Ok(auth) = base64::engine::general_purpose::STANDARD.decode(value) else {
                    break;
                };
                record.lock().unwrap().auth_plain.push(auth);
                if !reply(
                    &mut stream,
                    format!("{} PRIVATE_REMOTE_AUTH_REPLY\r\n", behavior.auth_status).as_bytes(),
                )
                .await
                {
                    break;
                }
            } else if command.starts_with("MAIL FROM:") {
                if !reply(&mut stream, b"250 sender accepted\r\n").await {
                    break;
                }
            } else if command.starts_with("RCPT TO:") {
                if !reply(
                    &mut stream,
                    format!(
                        "{} PRIVATE_REMOTE_RECIPIENT_REPLY\r\n",
                        behavior.rcpt_status
                    )
                    .as_bytes(),
                )
                .await
                {
                    break;
                }
            } else if command == "DATA" {
                if !reply(
                    &mut stream,
                    format!("{} PRIVATE_REMOTE_DATA_REPLY\r\n", behavior.data_status).as_bytes(),
                )
                .await
                {
                    break;
                }
                if behavior.data_status != 354 {
                    continue;
                }
                let mut body = Vec::new();
                loop {
                    let mut part = Vec::new();
                    let Ok(length) = stream.read_until(b'\n', &mut part).await else {
                        return;
                    };
                    if length == 0 {
                        return;
                    }
                    if part == b".\r\n" {
                        break;
                    }
                    body.extend(part);
                    if body.len() > 64 * 1024 {
                        return;
                    }
                }
                record.lock().unwrap().messages.push(body);
                if !behavior.final_delay.is_zero() {
                    let mut probe = [0u8; 1];
                    use tokio::io::AsyncReadExt;
                    tokio::select! {
                        _ = tokio::time::sleep(behavior.final_delay) => {},
                        result = stream.read(&mut probe) => {
                            if !matches!(result, Ok(1)) { let mut record = record.lock().unwrap(); record.peer_closed = true; record.completed = true; return; }
                        }
                    }
                }
                if behavior.drop_before_final {
                    break;
                }
                if !reply(
                    &mut stream,
                    format!(
                        "{} PRIVATE_REMOTE_ACCEPTANCE_REPLY\r\n",
                        behavior.final_status
                    )
                    .as_bytes(),
                )
                .await
                {
                    break;
                }
                if behavior.close_after_final {
                    break;
                }
            } else if command == "QUIT" {
                let _ = reply(&mut stream, b"221 bye\r\n").await;
                break;
            } else {
                let _ = reply(&mut stream, b"500 unsupported\r\n").await;
                break;
            }
        }
        record.lock().unwrap().completed = true;
    });
    Relay {
        port,
        observed,
        connections,
        task,
    }
}
