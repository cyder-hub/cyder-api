use std::{
    io,
    net::{SocketAddr, TcpListener},
};

pub struct MockUpstream {
    pub address: SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl MockUpstream {
    pub async fn start(router: axum::Router) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind isolated upstream");
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, router)
                .await
                .expect("serve isolated upstream");
        });
        Self { address, task }
    }
}

impl Drop for MockUpstream {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[tokio::test]
async fn mock_upstreams_are_isolated_and_close_after_fixture_failure() {
    use axum::{Router, routing::get};
    let first = MockUpstream::start(Router::new().route("/", get(|| async { "first" }))).await;
    let second = MockUpstream::start(Router::new().route("/", get(|| async { "second" }))).await;
    assert_ne!(first.address, second.address);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for (upstream, expected) in [(&first, "first"), (&second, "second")] {
        assert_eq!(
            client
                .get(format!("http://{}/", upstream.address))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            expected
        );
    }
    let address = first.address;
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _owned = first;
        panic!("synthetic fixture failure");
    }));
    assert!(failed.is_err());
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while tokio::net::TcpStream::connect(address).await.is_ok() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("dropped upstream must release listener");
    assert_eq!(
        client
            .get(format!("http://{}/", second.address))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "second"
    );
}

pub struct NetworkSentinel {
    role: &'static str,
    listener: TcpListener,
    pub address: SocketAddr,
}

impl NetworkSentinel {
    pub fn bind(role: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .unwrap_or_else(|_| panic!("failed to bind {role} network sentinel"));
        listener
            .set_nonblocking(true)
            .unwrap_or_else(|_| panic!("failed to configure {role} network sentinel"));
        let address = listener
            .local_addr()
            .unwrap_or_else(|_| panic!("failed to inspect {role} network sentinel"));
        Self {
            role,
            listener,
            address,
        }
    }

    pub fn assert_no_connection(&self) {
        match self.listener.accept() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            Ok(_) => panic!("offline command connected to the {} sentinel", self.role),
            Err(_) => panic!("failed to inspect the {} sentinel", self.role),
        }
    }
}
