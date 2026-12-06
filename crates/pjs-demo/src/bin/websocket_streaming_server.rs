//! Binary entry point for the WebSocket streaming demo server.
//!
//! The router, state, and handlers live in [`pjs_demo::servers::websocket_streaming`]
//! so integration tests can build and drive the same [`axum::Router`] directly.

use clap::Parser;
use pjs_demo::servers::websocket_streaming::run;
use pjson_rs::ApplicationResult;
use std::net::{IpAddr, SocketAddr};

#[derive(Parser, Debug)]
#[command(name = "websocket-streaming-server")]
#[command(about = "PJS WebSocket streaming demonstration server")]
struct Args {
    /// Server address
    #[arg(long, default_value = "127.0.0.1")]
    host: IpAddr,

    /// Server port
    #[arg(short, long, default_value = "3001")]
    port: u16,
}

#[tokio::main]
async fn main() -> ApplicationResult<()> {
    let args = Args::parse();
    tracing_subscriber::fmt::init();
    run(SocketAddr::new(args.host, args.port)).await
}
