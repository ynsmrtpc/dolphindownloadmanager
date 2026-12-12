//! Native Messaging stdio loop forwarding 4-byte LE JSON frames to `ddm-ipc`.

use anyhow::Result;
use ddm_ipc::{read_frame_sync, write_json_frame_sync, IpcClient, IpcRequest, IpcResponse};
use std::io::{Read, Write};
use tracing::{debug, warn};

/// Decodes one JSON frame, forwards it to DDM via `client` (socket -> HTTP fallback),
/// and returns an [`IpcResponse`].
pub async fn process_frame(client: &IpcClient, payload: &[u8]) -> IpcResponse {
    let req: IpcRequest = match serde_json::from_slice(payload) {
        Ok(req) => req,
        Err(err) => {
            warn!("malformed Native Messaging JSON request: {err}");
            return IpcResponse::error(format!("invalid native messaging JSON: {err}"));
        }
    };

    match client.send_with_fallback(&req).await {
        Ok(resp) => resp,
        Err(err) => {
            warn!("failed to reach Dolphin Download Manager: {err}");
            IpcResponse::error(format!(
                "Dolphin Download Manager is unreachable ({err})"
            ))
        }
    }
}

/// Runs the blocking 4-byte LE length-prefixed Native Messaging loop until EOF on `reader`.
pub fn run_stdio_loop<R: Read, W: Write>(
    reader: &mut R,
    writer: &mut W,
    client: &IpcClient,
    rt: &tokio::runtime::Handle,
) -> Result<usize> {
    let mut processed = 0usize;

    loop {
        let Some(frame) = read_frame_sync(reader)? else {
            debug!("Native Messaging stdin EOF after {processed} messages");
            return Ok(processed);
        };

        let response = rt.block_on(process_frame(client, &frame));
        write_json_frame_sync(writer, &response)?;
        processed += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use ddm_ipc::{
        write_frame_sync, BrowserBatchPayload, BrowserDownloadPayload, IpcHandler, IpcResult,
        LocalHttpBridge, StatusSummary, APP_NAME,
    };
    use std::io::Cursor;
    use std::sync::Arc;
    use tokio_util::sync::CancellationToken;
    use uuid::Uuid;

    struct StubHandler;

    #[async_trait]
    impl IpcHandler for StubHandler {
        async fn handle_add_download(&self, _payload: BrowserDownloadPayload) -> IpcResult<Uuid> {
            Ok(Uuid::nil())
        }

        async fn handle_add_batch(&self, payload: BrowserBatchPayload) -> IpcResult<Vec<Uuid>> {
            Ok(vec![Uuid::nil(); payload.items.len()])
        }

        async fn handle_status(&self) -> IpcResult<StatusSummary> {
            Ok(StatusSummary {
                active_downloads: 1,
                total_speed_bps: 512_000,
            })
        }
    }

    #[test]
    fn stdio_loop_handles_4byte_le_frames_and_malformed_json() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let cancel = CancellationToken::new();

        let (addr, handle) = rt.block_on(async {
            let bridge =
                LocalHttpBridge::bind("127.0.0.1:0".parse().unwrap(), Arc::new(StubHandler))
                    .await
                    .unwrap();
            let addr = bridge.local_addr();
            let handle = bridge.spawn(cancel.clone());
            (addr, handle)
        });

        let mut input_bytes = Vec::new();
        write_frame_sync(&mut input_bytes, br#"{"type":"ping"}"#).unwrap();
        write_frame_sync(&mut input_bytes, br#"{"not":"valid"}"#).unwrap();
        write_frame_sync(&mut input_bytes, br#"{"type":"get_status"}"#).unwrap();

        let mut reader = Cursor::new(input_bytes);
        let mut writer = Vec::new();
        let client = IpcClient::with_socket("/tmp/ddm-nonexistent-test.sock")
            .with_http_addr(Some(addr));

        let count = run_stdio_loop(&mut reader, &mut writer, &client, rt.handle()).unwrap();
        assert_eq!(count, 3);

        let mut out_cursor = Cursor::new(writer);
        let r1: IpcResponse = ddm_ipc::read_json_frame_sync(&mut out_cursor).unwrap().unwrap();
        match r1 {
            IpcResponse::Pong { ok, app, .. } => {
                assert!(ok);
                assert_eq!(app, APP_NAME);
            }
            other => panic!("unexpected r1: {other:?}"),
        }

        let r2: IpcResponse = ddm_ipc::read_json_frame_sync(&mut out_cursor).unwrap().unwrap();
        assert!(!r2.is_ok());

        let r3: IpcResponse = ddm_ipc::read_json_frame_sync(&mut out_cursor).unwrap().unwrap();
        assert_eq!(
            r3,
            IpcResponse::Status {
                ok: true,
                active_downloads: 1,
                total_speed_bps: 512_000,
            }
        );

        assert!(ddm_ipc::read_frame_sync(&mut out_cursor).unwrap().is_none());

        rt.block_on(async {
            cancel.cancel();
            handle.await.unwrap().unwrap();
        });
    }
}
