use atimage::{parse_service_args, transport::ServiceError, ServiceServer};

mod service_metadata;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    std::hint::black_box(service_metadata::RECORD);
    if atimage::imaging::clipboard::run_x11_clipboard_owner_if_requested().await {
        return;
    }
    if let Err(error) = run().await {
        eprintln!("{}: {}", error.code, error.message);
        std::process::exit(1);
    }
}

async fn run() -> Result<(), ServiceError> {
    let options = parse_service_args(std::env::args_os().skip(1))?;
    let server = ServiceServer::bind(
        options.endpoint_path,
        options.data_directory,
        env!("CARGO_PKG_VERSION"),
    )
    .await?;
    let stop = server.stop_handle();
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            if let Ok(mut terminate) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                tokio::select! { _ = tokio::signal::ctrl_c() => {}, _ = terminate.recv() => {} }
                stop.notify_one();
            }
        }
        #[cfg(not(unix))]
        if tokio::signal::ctrl_c().await.is_ok() {
            stop.notify_one();
        }
    });
    server.run().await
}
