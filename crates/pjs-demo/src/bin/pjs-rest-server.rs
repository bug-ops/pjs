//! The PJS REST routes (`/pjs/*`) over the in-memory adapters, as a runnable
//! server for live testing, with configurable retention limits and optional
//! API key authentication. It serves through `serve_with_limits` with the
//! default connection limits.
//!
//! ```text
//! cargo run -p pjs-demo --bin pjs-rest-server -- \
//!     --max-sessions 16 --max-retained-bytes 1048576 --api-key alice=secret
//! ```

use clap::Parser;
use pjson_rs::domain::config::limits::{DEFAULT_MAX_RETAINED_BYTES, DEFAULT_MAX_SESSIONS};
use pjson_rs::domain::principal::PrincipalName;
use pjson_rs::infrastructure::{
    adapters::{GatInMemoryStreamRepository, InMemoryEventPublisher},
    http::{
        ConnectionLimits, HttpServerConfig, PjsAppState, ShutdownConfig,
        auth::{ApiKeyAuthLayer, ApiKeyConfig},
        create_pjs_router, create_pjs_router_with_auth, serve_with_limits,
    },
};
use std::error::Error;
use std::net::{IpAddr, SocketAddr};
use std::num::NonZeroUsize;
use std::sync::Arc;
use tokio::net::TcpListener;

/// One `OWNER=KEY` command line value.
#[derive(Clone)]
struct ApiKey {
    owner: PrincipalName,
    key: String,
}

fn parse_api_key(value: &str) -> Result<ApiKey, String> {
    let (owner, key) = value.split_once('=').ok_or("expected OWNER=KEY")?;
    let owner = PrincipalName::new(owner).map_err(|error| error.to_string())?;
    Ok(ApiKey {
        owner,
        key: key.to_owned(),
    })
}

#[derive(Parser)]
#[command(name = "pjs-rest-server")]
#[command(about = "PJS REST API server for live testing")]
struct Args {
    /// Server address
    #[arg(long, default_value = "127.0.0.1")]
    host: IpAddr,

    /// Server port
    #[arg(short, long, default_value = "3000")]
    port: u16,

    /// Sessions the repository holds at most
    #[arg(long, default_value_t = DEFAULT_MAX_SESSIONS)]
    max_sessions: NonZeroUsize,

    /// Bytes the repository retains at most
    #[arg(long, default_value_t = DEFAULT_MAX_RETAINED_BYTES)]
    max_retained_bytes: NonZeroUsize,

    /// Require one of these keys on every route but `/pjs/health`; repeatable.
    /// Visible to other local users in the process list, so use test keys only.
    #[arg(long = "api-key", value_name = "OWNER=KEY", value_parser = parse_api_key)]
    api_keys: Vec<ApiKey>,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    tracing_subscriber::fmt::init();

    let router = if args.api_keys.is_empty() {
        create_pjs_router()
    } else {
        let keys = args
            .api_keys
            .iter()
            .map(|entry| (entry.owner.clone(), entry.key.as_str()));
        let auth = ApiKeyAuthLayer::new(ApiKeyConfig::new(keys)?);
        create_pjs_router_with_auth(&HttpServerConfig::default(), auth)?
    };
    let repository =
        GatInMemoryStreamRepository::with_limits(args.max_sessions, args.max_retained_bytes);
    let app = router.with_state(PjsAppState::new(
        Arc::new(repository),
        Arc::new(InMemoryEventPublisher::new()),
    ));

    let listener = TcpListener::bind(SocketAddr::new(args.host, args.port)).await?;
    tracing::info!("listening on http://{}", listener.local_addr()?);
    serve_with_limits(
        listener,
        app,
        ConnectionLimits::default(),
        ShutdownConfig::default(),
    )
    .await?;
    Ok(())
}
