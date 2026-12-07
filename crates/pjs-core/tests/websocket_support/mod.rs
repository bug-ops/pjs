//! Helpers shared by the WebSocket integration tests.

use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async,
    tungstenite::{
        Error,
        handshake::server::{Request, Response},
        http::header::SEC_WEBSOCKET_PROTOCOL,
    },
};

/// Server side of a handshake that selects `pjs.v1` when the client offers it,
/// as `PjsWebSocketClient` requires.
#[expect(
    clippy::result_large_err,
    reason = "the callback and result types are fixed by tungstenite"
)]
pub async fn accept_pjs<S>(stream: S) -> Result<WebSocketStream<S>, Error>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    accept_hdr_async(stream, |request: &Request, mut response: Response| {
        if let Some(offered) = request.headers().get(SEC_WEBSOCKET_PROTOCOL) {
            response
                .headers_mut()
                .insert(SEC_WEBSOCKET_PROTOCOL, offered.clone());
        }
        Ok(response)
    })
    .await
}
