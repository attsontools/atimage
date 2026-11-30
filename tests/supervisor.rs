use std::io;
use std::net::TcpListener as StdTcpListener;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use atimage::{
    write_endpoint, Endpoint, ServiceClient, ServiceLaunchSpec, ServiceLauncher, ServiceProcess,
    ServiceServer, ServiceSupervisor, ServiceSupervisorError,
};

const RUNNING: i32 = i32::MIN;

#[derive(Default)]
struct ServerLauncher {
    launches: AtomicUsize,
    drops: Arc<AtomicUsize>,
    tasks: Mutex<Vec<tokio::task::AbortHandle>>,
}

impl ServerLauncher {
    fn launch_count(&self) -> usize {
        self.launches.load(Ordering::SeqCst)
    }

    fn drop_count(&self) -> usize {
        self.drops.load(Ordering::SeqCst)
    }

    fn abort_all(&self) {
        for task in self.tasks.lock().unwrap().drain(..) {
            task.abort();
        }
    }
}

impl ServiceLauncher for ServerLauncher {
    fn launch(
        &self,
        spec: &ServiceLaunchSpec,
    ) -> Result<Box<dyn ServiceProcess>, ServiceSupervisorError> {
        self.launches.fetch_add(1, Ordering::SeqCst);
        let exit_code = Arc::new(AtomicI32::new(RUNNING));
        let task_exit_code = exit_code.clone();
        let endpoint_path = spec.endpoint_path.clone();
        let data_directory = spec.data_directory.clone();
        let service_version = spec.service_version.clone();
        let task = tokio::spawn(async move {
            let result =
                match ServiceServer::bind(endpoint_path, data_directory, service_version).await {
                    Ok(server) => server.run().await,
                    Err(error) => Err(error),
                };
            task_exit_code.store(if result.is_ok() { 0 } else { 1 }, Ordering::SeqCst);
        });
        self.tasks.lock().unwrap().push(task.abort_handle());
        Ok(Box::new(TestProcess {
            exit_code,
            drops: self.drops.clone(),
        }))
    }
}

struct TestProcess {
    exit_code: Arc<AtomicI32>,
    drops: Arc<AtomicUsize>,
}

impl ServiceProcess for TestProcess {
    fn try_exit(&mut self) -> io::Result<Option<i32>> {
        let code = self.exit_code.load(Ordering::SeqCst);
        Ok((code != RUNNING).then_some(code))
    }
}

impl Drop for TestProcess {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

struct PanicLauncher;

impl ServiceLauncher for PanicLauncher {
    fn launch(
        &self,
        _spec: &ServiceLaunchSpec,
    ) -> Result<Box<dyn ServiceProcess>, ServiceSupervisorError> {
        panic!("compatible external services must be reused")
    }
}

#[tokio::test]
async fn reuses_a_compatible_external_service_without_owning_it() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("image-service");
    let endpoint = data.join("service.endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), env!("CARGO_PKG_VERSION"))
        .await
        .unwrap();
    let stop = server.stop_handle();
    let task = tokio::spawn(server.run());
    let mut supervisor = supervisor(&endpoint, &data, Arc::new(PanicLauncher));

    supervisor.connect().await.unwrap();
    supervisor.disconnect();
    ServiceClient::connect(&endpoint, &data, "still-running")
        .await
        .expect("disconnect must not terminate an external service");

    stop.notify_one();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn concurrent_supervisors_converge_on_the_single_lease_owner() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("image-service");
    let endpoint = data.join("service.endpoint.json");
    let launcher = Arc::new(ServerLauncher::default());
    let mut first = supervisor(&endpoint, &data, launcher.clone());
    let mut second = supervisor(&endpoint, &data, launcher.clone());

    let (first_client, second_client) = tokio::join!(first.connect(), second.connect());
    first_client.unwrap();
    second_client.unwrap();

    assert_eq!(launcher.launch_count(), 2);
    launcher.abort_all();
}

#[tokio::test]
async fn stale_endpoint_and_matching_lease_are_replaced_before_launch() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("image-service");
    std::fs::create_dir_all(&data).unwrap();
    let endpoint = data.join("service.endpoint.json");
    let listener = StdTcpListener::bind(("127.0.0.1", 0)).unwrap();
    let stale_port = listener.local_addr().unwrap().port();
    drop(listener);
    write_endpoint(
        &endpoint,
        &Endpoint {
            port: stale_port,
            token: "stale-token".into(),
            service_version: env!("CARGO_PKG_VERSION").into(),
        },
    )
    .unwrap();
    std::fs::write(data.join("service.lock"), "stale-token\n123\n").unwrap();
    let launcher = Arc::new(ServerLauncher::default());
    let mut supervisor = supervisor(&endpoint, &data, launcher.clone());

    supervisor.connect().await.unwrap();

    assert_eq!(launcher.launch_count(), 1);
    launcher.abort_all();
}

#[tokio::test]
async fn disconnect_releases_handle_but_keeps_background_service() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("image-service");
    let endpoint = data.join("service.endpoint.json");
    let launcher = Arc::new(ServerLauncher::default());
    let mut supervisor = supervisor(&endpoint, &data, launcher.clone());

    supervisor.connect().await.unwrap();
    assert_eq!(launcher.drop_count(), 0);
    supervisor.disconnect();
    assert_eq!(launcher.drop_count(), 1);
    ServiceClient::connect(&endpoint, &data, "background")
        .await
        .unwrap();
    launcher.abort_all();
}

fn supervisor(
    endpoint: &std::path::Path,
    data: &std::path::Path,
    launcher: Arc<dyn ServiceLauncher>,
) -> ServiceSupervisor {
    ServiceSupervisor::with_launcher(
        endpoint.to_path_buf(),
        data.to_path_buf(),
        "supervisor-test",
        env!("CARGO_PKG_VERSION"),
        Duration::from_secs(2),
        launcher,
    )
}

#[tokio::test]
async fn version_takeover_gracefully_stops_old_owner_before_launching() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("image-service");
    let endpoint = data.join("service.endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), "0.0.0-old")
        .await
        .unwrap();
    let old = tokio::spawn(server.run());
    let launcher = Arc::new(ServerLauncher::default());
    let mut supervisor = supervisor(&endpoint, &data, launcher.clone());
    supervisor
        .connect()
        .await
        .expect("same-root authenticated old owner must yield");
    tokio::time::timeout(Duration::from_secs(1), old)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(launcher.launch_count(), 1);
    launcher.abort_all();
}

#[tokio::test]
async fn standalone_reconnects_after_a_service_disconnect_without_stopping_the_background_owner() {
    use atimage::StandaloneService;
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("image-service");
    let endpoint = data.join("service.endpoint.json");
    let launcher = Arc::new(ServerLauncher::default());
    let standalone = StandaloneService::new(supervisor(&endpoint, &data, launcher.clone()));
    standalone.connect().await.unwrap();
    standalone.disconnect().await;
    standalone.connect().await.unwrap();
    standalone
        .request("image.capture.shortcut.get", serde_json::json!({}))
        .await
        .unwrap();
    assert_eq!(launcher.launch_count(), 1);
    launcher.abort_all();
}

#[tokio::test]
async fn real_background_process_survives_supervisor_disconnect_and_stops_gracefully() {
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("image-service");
    let endpoint = data.join("service.endpoint.json");
    let mut supervisor = ServiceSupervisor::new(
        endpoint.clone(),
        data.clone(),
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_atimage-service")),
        "actual-process",
        env!("CARGO_PKG_VERSION"),
        Duration::from_secs(3),
    );
    let client = supervisor.connect().await.unwrap();
    supervisor.disconnect();
    drop(supervisor);
    let request = client
        .request("image.capture.shortcut.get", serde_json::json!({}))
        .await;
    let shutdown = client.shutdown().await;
    assert!(
        request.is_ok(),
        "background process must outlive its launching shell connection"
    );
    shutdown.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while endpoint.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn standalone_requests_recover_when_the_background_owner_exits() {
    use atimage::StandaloneService;
    let temporary = tempfile::tempdir().unwrap();
    let data = temporary.path().join("image-service");
    let endpoint = data.join("service.endpoint.json");
    let server = ServiceServer::bind(endpoint.clone(), data.clone(), env!("CARGO_PKG_VERSION"))
        .await
        .unwrap();
    let stop = server.stop_handle();
    let old = tokio::spawn(server.run());
    let launcher = Arc::new(ServerLauncher::default());
    let standalone = StandaloneService::new(supervisor(&endpoint, &data, launcher.clone()));
    standalone.connect().await.unwrap();
    stop.notify_one();
    old.await.unwrap().unwrap();
    let recovered = tokio::time::timeout(Duration::from_millis(250), async {
        loop {
            if standalone
                .request("image.capture.shortcut.get", serde_json::json!({}))
                .await
                .is_ok()
            {
                return;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    launcher.abort_all();
    assert!(
        recovered.is_ok(),
        "next request must reconnect and restart an unavailable service"
    );
    assert_eq!(launcher.launch_count(), 1);
}
