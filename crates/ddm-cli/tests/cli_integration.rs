use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::process::Command;

async fn spawn_test_http_server(body: &'static [u8]) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let first_line = req.lines().next().unwrap_or("");
                if first_line.starts_with("HEAD ") {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                } else {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nContent-Type: application/octet-stream\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                }
                let _ = stream.flush().await;
            });
        }
    });
    (addr, handle)
}

#[tokio::test]
async fn cli_probe_download_list_and_status_end_to_end() {
    let payload: &'static [u8] = b"Dolphin Download Manager CLI integration test payload!";
    let expected_sha256 = hex::encode(Sha256::digest(payload));
    let (addr, server_handle) = spawn_test_http_server(payload).await;

    let tmp_dir = std::env::temp_dir().join(format!("ddm-cli-e2e-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let db_path = tmp_dir.join("test.db");
    let out_dir = tmp_dir.join("downloads");
    std::fs::create_dir_all(&out_dir).unwrap();

    let bin = env!("CARGO_BIN_EXE_ddm");
    let url = format!("http://{addr}/sample.bin");

    // 1. probe
    let probe_out = Command::new(bin)
        .args(["--db", db_path.to_str().unwrap(), "probe", &url])
        .output()
        .await
        .expect("run ddm probe");
    assert!(
        probe_out.status.success(),
        "probe failed: {}",
        String::from_utf8_lossy(&probe_out.stderr)
    );
    let probe_stdout = String::from_utf8_lossy(&probe_out.stdout);
    assert!(probe_stdout.contains("sample.bin"));
    assert!(probe_stdout.contains("Accept-Ranges"));

    // 2. download with checksum verification
    let checksum_arg = format!("sha256:{expected_sha256}");
    let dl_out = Command::new(bin)
        .args([
            "--db",
            db_path.to_str().unwrap(),
            "download",
            &url,
            "-o",
            out_dir.to_str().unwrap(),
            "-n",
            "2",
            "--checksum",
            &checksum_arg,
        ])
        .output()
        .await
        .expect("run ddm download");
    assert!(
        dl_out.status.success(),
        "download failed: stdout={} stderr={}",
        String::from_utf8_lossy(&dl_out.stdout),
        String::from_utf8_lossy(&dl_out.stderr)
    );
    let downloaded_file = out_dir.join("sample.bin");
    assert_eq!(std::fs::read(&downloaded_file).unwrap(), payload);

    // 3. list
    let list_out = Command::new(bin)
        .args(["--db", db_path.to_str().unwrap(), "list", "--status", "completed"])
        .output()
        .await
        .expect("run ddm list");
    assert!(list_out.status.success());
    assert!(String::from_utf8_lossy(&list_out.stdout).contains("sample.bin"));

    // 4. status
    let status_out = Command::new(bin)
        .args(["--db", db_path.to_str().unwrap(), "status"])
        .output()
        .await
        .expect("run ddm status");
    assert!(status_out.status.success());
    assert!(String::from_utf8_lossy(&status_out.stdout).contains("Completed    : 1"));

    server_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
