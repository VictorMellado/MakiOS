// SPDX-License-Identifier: GPL-3.0-or-later
//! WebSocket → VNC proxy, so the UI can show a VM's screen with noVNC.

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::response::Response;
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::api::Shared;
use crate::error::{ApiError, ApiResult};

pub async fn vnc_ws(State(s): State<Shared>, Path(uuid): Path<String>, ws: WebSocketUpgrade) -> ApiResult<Response> {
    let st = s.clone();
    let (host, port) = tokio::task::spawn_blocking(move || st.libvirt.vnc_endpoint(&uuid)).await??;
    let tcp = TcpStream::connect((host.as_str(), port))
        .await
        .map_err(|e| ApiError::Libvirt(format!("no se pudo conectar a la pantalla de la VM: {e}")))?;
    Ok(ws.protocols(["binary"]).on_upgrade(move |socket| pipe(socket, tcp)))
}

async fn pipe(socket: WebSocket, tcp: TcpStream) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (mut tcp_rx, mut tcp_tx) = tcp.into_split();

    let to_vnc = async {
        while let Some(Ok(msg)) = ws_rx.next().await {
            let data = match msg {
                Message::Binary(b) => b,
                Message::Text(t) => t.as_bytes().to_vec().into(),
                Message::Close(_) => break,
                _ => continue,
            };
            if tcp_tx.write_all(&data).await.is_err() {
                break;
            }
        }
    };
    let to_ws = async {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match tcp_rx.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if ws_tx.send(Message::Binary(buf[..n].to_vec().into())).await.is_err() {
                        break;
                    }
                }
            }
        }
        let _ = ws_tx.close().await;
    };
    tokio::select! {
        _ = to_vnc => {},
        _ = to_ws => {},
    }
}
