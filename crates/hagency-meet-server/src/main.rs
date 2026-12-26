use clap::Parser;
use hagency_meet_server::{router, Config};
use std::net::SocketAddr;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt::init();
    let config = Config::parse();
    let addr = config.listen_addr;
    let router = router(config).await?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("Hagency Meet listening on {}", listener.local_addr()?);
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
