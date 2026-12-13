//! Integration tests for `ddm_core::protocols` (FTP, HLS, DASH) and `ddm_core::media` (FFmpeg).

use ddm_core::error::DdmError;
use ddm_core::media::{
    concat_hls_segments, detect_ffmpeg, embed_subtitles_into_mp4, extract_audio, ffmpeg_version,
    find_ffmpeg, mux_video_audio, AudioFormat, SubtitleFile,
};
use ddm_core::models::{AuthConfig, Protocol};
use ddm_core::protocols::dash::{
    download_dash_tracks, parse_iso8601_duration, parse_mpd, DashDownloadConfig,
};
use ddm_core::protocols::ftp::{download_ftp, probe_ftp, FtpOptions};
use ddm_core::protocols::hls::{
    download_hls_tracks, download_hls_url, fetch_playlist, parse_m3u8, HlsDownloadConfig,
    HlsPlaylist, HlsRequestConfig,
};
use ddm_core::protocols::{detect_protocol, MediaTrackKind};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ddm_test_{prefix}_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

// ---------------------------------------------------------------------------
// 1. Protocol detection
// ---------------------------------------------------------------------------

#[test]
fn protocol_detection_urls_and_content_types() {
    assert_eq!(
        detect_protocol("ftp://mirror.example.org/pub/linux.iso", None),
        Protocol::Ftp
    );
    assert_eq!(
        detect_protocol("ftps://secure.example.org/file.zip", None),
        Protocol::Ftps
    );
    assert_eq!(
        detect_protocol("sftp://host.example.org/archive.tar.gz", None),
        Protocol::Sftp
    );
    assert_eq!(
        detect_protocol("https://cdn.example.com/live/master.m3u8?token=xyz", None),
        Protocol::Hls
    );
    assert_eq!(
        detect_protocol("https://cdn.example.com/vod/manifest.mpd", None),
        Protocol::Dash
    );
    assert_eq!(
        detect_protocol(
            "https://cdn.example.com/stream?id=42",
            Some("application/vnd.apple.mpegurl; charset=utf-8")
        ),
        Protocol::Hls
    );
    assert_eq!(
        detect_protocol(
            "https://cdn.example.com/stream?id=42",
            Some("application/dash+xml")
        ),
        Protocol::Dash
    );
    assert_eq!(
        detect_protocol("https://example.com/archive.zip", Some("application/zip")),
        Protocol::Https
    );
    assert_eq!(
        detect_protocol("http://example.com/archive.zip", None),
        Protocol::Http
    );
}

// ---------------------------------------------------------------------------
// 2. Local Mock TCP FTP Server & Client Tests
// ---------------------------------------------------------------------------

async fn spawn_mock_ftp_server(
    payload: Vec<u8>,
    use_epsv: bool,
    require_auth: Option<(String, String)>,
) -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock ftp");
    let addr = listener.local_addr().expect("ftp local addr");
    let rest_seen = Arc::new(AtomicUsize::new(0));
    let rest_seen_clone = Arc::clone(&rest_seen);

    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let payload = payload.clone();
            let require_auth = require_auth.clone();
            let rest_seen = Arc::clone(&rest_seen_clone);

            tokio::spawn(async move {
                let (r, mut w) = stream.into_split();
                let mut reader = BufReader::new(r);
                let _ = w.write_all(b"220-DDM Mock FTP\r\n220 Ready\r\n").await;

                let mut user = String::new();
                let mut rest_offset: usize = 0;
                let mut pending_data_listener: Option<TcpListener> = None;

                loop {
                    let mut line = String::new();
                    let n = match reader.read_line(&mut line).await {
                        Ok(n) => n,
                        Err(_) => break,
                    };
                    if n == 0 {
                        break;
                    }
                    let cmd_line = line.trim_end_matches(&['\r', '\n'][..]);
                    let (cmd, arg) = cmd_line
                        .split_once(' ')
                        .map(|(c, a)| (c.to_ascii_uppercase(), a.trim()))
                        .unwrap_or_else(|| (cmd_line.to_ascii_uppercase(), ""));

                    match cmd.as_str() {
                        "USER" => {
                            user = arg.to_string();
                            let _ = w.write_all(b"331 Password required\r\n").await;
                        }
                        "PASS" => {
                            if let Some((exp_u, exp_p)) = &require_auth {
                                if &user != exp_u || arg != exp_p {
                                    let _ = w.write_all(b"530 Login incorrect\r\n").await;
                                    continue;
                                }
                            }
                            let _ = w.write_all(b"230 Login successful\r\n").await;
                        }
                        "TYPE" => {
                            let _ = w.write_all(b"200 Switching to Binary mode\r\n").await;
                        }
                        "SIZE" => {
                            if arg == "missing.bin" {
                                let _ = w.write_all(b"550 File not found\r\n").await;
                            } else {
                                let resp = format!("213 {}\r\n", payload.len());
                                let _ = w.write_all(resp.as_bytes()).await;
                            }
                        }
                        "MDTM" => {
                            let _ = w.write_all(b"213 20260115123045\r\n").await;
                        }
                        "REST" => {
                            rest_offset = arg.parse::<usize>().unwrap_or(0);
                            if rest_offset > 0 {
                                rest_seen.store(rest_offset, Ordering::SeqCst);
                            }
                            let resp = format!("350 Restarting at {rest_offset}\r\n");
                            let _ = w.write_all(resp.as_bytes()).await;
                        }
                        "EPSV" => {
                            if !use_epsv {
                                let _ = w.write_all(b"502 EPSV not implemented\r\n").await;
                                continue;
                            }
                            let dl = TcpListener::bind("127.0.0.1:0").await.unwrap();
                            let port = dl.local_addr().unwrap().port();
                            pending_data_listener = Some(dl);
                            let resp = format!("229 Entering Extended Passive Mode (|||{port}|)\r\n");
                            let _ = w.write_all(resp.as_bytes()).await;
                        }
                        "PASV" => {
                            let dl = TcpListener::bind("127.0.0.1:0").await.unwrap();
                            let port = dl.local_addr().unwrap().port();
                            pending_data_listener = Some(dl);
                            let p1 = port >> 8;
                            let p2 = port & 0xff;
                            let resp = format!("227 Entering Passive Mode (127,0,0,1,{p1},{p2})\r\n");
                            let _ = w.write_all(resp.as_bytes()).await;
                        }
                        "RETR" => {
                            if arg == "missing.bin" {
                                let _ = w.write_all(b"550 File not found\r\n").await;
                                continue;
                            }
                            let Some(dl) = pending_data_listener.take() else {
                                let _ = w.write_all(b"425 Use PASV first\r\n").await;
                                continue;
                            };
                            let _ = w.write_all(b"150 Opening BINARY mode data connection\r\n").await;
                            if let Ok((mut data_sock, _)) = dl.accept().await {
                                let slice = if rest_offset <= payload.len() {
                                    &payload[rest_offset..]
                                } else {
                                    &[]
                                };
                                let _ = data_sock.write_all(slice).await;
                                let _ = data_sock.shutdown().await;
                            }
                            rest_offset = 0;
                            let _ = w.write_all(b"226 Transfer complete\r\n").await;
                        }
                        "QUIT" => {
                            let _ = w.write_all(b"221 Goodbye\r\n").await;
                            break;
                        }
                        _ => {
                            let _ = w.write_all(b"500 Unknown command\r\n").await;
                        }
                    }
                }
            });
        }
    });

    (addr, rest_seen)
}

#[tokio::test]
async fn ftp_probe_full_download_and_resume_pasv() {
    let temp_dir = temp_test_dir("ftp_pasv");
    let payload: Vec<u8> = (0..16_384).map(|i| (i % 251) as u8).collect();
    let (addr, rest_seen) = spawn_mock_ftp_server(payload.clone(), false, None).await;
    let url = format!("ftp://{addr}/pub/sample.bin");

    // 1. Probe
    let info = probe_ftp(&url, &FtpOptions::default())
        .await
        .expect("probe ftp");
    assert_eq!(info.size, Some(payload.len() as u64));
    assert!(info.resumable);
    assert!(info.last_modified.is_some());

    // 2. Full download via PASV fallback
    let full_dest = temp_dir.join("full.bin");
    let progress_calls = Arc::new(AtomicUsize::new(0));
    let pc = Arc::clone(&progress_calls);
    let opts = FtpOptions {
        progress_callback: Some(Arc::new(move |_| {
            pc.fetch_add(1, Ordering::Relaxed);
        })),
        ..Default::default()
    };
    let res = download_ftp(&url, &full_dest, &opts, CancellationToken::new())
        .await
        .expect("full ftp download");
    assert_eq!(res.bytes_written, payload.len() as u64);
    assert_eq!(std::fs::read(&full_dest).unwrap(), payload);
    assert!(progress_calls.load(Ordering::Relaxed) >= 1);

    // 3. Resume from offset 4096 using REST
    let resume_dest = temp_dir.join("resumed.bin");
    std::fs::write(&resume_dest, &payload[..4096]).unwrap();
    let resume_opts = FtpOptions {
        offset: 4096,
        ..Default::default()
    };
    let res2 = download_ftp(&url, &resume_dest, &resume_opts, CancellationToken::new())
        .await
        .expect("resumed ftp download");
    assert_eq!(res2.resumed_from, 4096);
    assert_eq!(res2.bytes_written, payload.len() as u64);
    assert_eq!(rest_seen.load(Ordering::SeqCst), 4096);
    assert_eq!(std::fs::read(&resume_dest).unwrap(), payload);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn ftp_epsv_auth_and_error_handling() {
    let temp_dir = temp_test_dir("ftp_epsv");
    let payload = b"EPSV authenticated FTP payload!".to_vec();
    let (addr, _) = spawn_mock_ftp_server(
        payload.clone(),
        true,
        Some(("dolphin".to_string(), "s3cr3t".to_string())),
    )
    .await;

    // Bad credentials -> AuthRequired
    let bad_url = format!("ftp://dolphin:wrong@{addr}/file.bin");
    let err = probe_ftp(&bad_url, &FtpOptions::default())
        .await
        .expect_err("bad password must fail");
    assert!(matches!(err, DdmError::AuthRequired(_)));

    // Good AuthConfig override + EPSV
    let url = format!("ftp://{addr}/file.bin");
    let opts = FtpOptions {
        auth: Some(AuthConfig::Basic {
            username: "dolphin".to_string(),
            password: "s3cr3t".to_string(),
        }),
        ..Default::default()
    };
    let dest = temp_dir.join("epsv.bin");
    let res = download_ftp(&url, &dest, &opts, CancellationToken::new())
        .await
        .expect("epsv download");
    assert_eq!(res.bytes_written, payload.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), payload);

    // Pre-cancelled token -> Cancelled
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let cancel_err = download_ftp(&url, &temp_dir.join("c.bin"), &opts, cancelled)
        .await
        .expect_err("cancelled ftp download");
    assert!(matches!(cancel_err, DdmError::Cancelled));

    let _ = std::fs::remove_dir_all(&temp_dir);
}

// ---------------------------------------------------------------------------
// 3. HLS Parsing & Concurrent Mock HTTP Download Tests
// ---------------------------------------------------------------------------

#[test]
fn hls_master_and_media_parsing() {
    let master_m3u8 = r#"#EXTM3U
#EXT-X-VERSION:6
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aac",NAME="English",LANGUAGE="en",DEFAULT=YES,AUTOSELECT=YES,URI="audio/en.m3u8"
#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="subs",NAME="English CC",LANGUAGE="en",DEFAULT=NO,URI="subs/en.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=8000000,RESOLUTION=3840x2160,FRAME-RATE=60.000,CODECS="avc1.640033,mp4a.40.2",AUDIO="aac",SUBTITLES="subs"
video/2160p.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2800000,RESOLUTION=1280x720,CODECS="avc1.4d401f,mp4a.40.2",AUDIO="aac"
https://cdn.other.example/720p.m3u8
"#;

    let parsed = parse_m3u8(master_m3u8, "https://media.example.com/hls/master.m3u8")
        .expect("parse master");
    let HlsPlaylist::Master(master) = parsed else {
        panic!("expected Master playlist");
    };
    assert_eq!(master.variants.len(), 2);
    assert_eq!(
        master.variants[0].uri,
        "https://media.example.com/hls/video/2160p.m3u8"
    );
    assert_eq!(
        master.variants[1].uri,
        "https://cdn.other.example/720p.m3u8"
    );

    let stream_info = master.to_stream_info("https://media.example.com/hls/master.m3u8");
    assert_eq!(stream_info.protocol, Protocol::Hls);
    assert_eq!(stream_info.variants.len(), 2);
    assert!(stream_info.variants[0].label.starts_with("4K"));
    assert_eq!(stream_info.audio_tracks.len(), 1);
    assert_eq!(stream_info.subtitle_tracks.len(), 1);

    let media_m3u8 = r#"#EXTM3U
#EXT-X-VERSION:7
#EXT-X-TARGETDURATION:6
#EXT-X-MEDIA-SEQUENCE:10
#EXT-X-MAP:URI="init.mp4"
#EXT-X-KEY:METHOD=AES-128,URI="keys/key.bin",IV=0x00000000000000000000000000000001
#EXTINF:5.5,First Segment
seg0.m4s
#EXT-X-BYTERANGE:1024@512
#EXTINF:6.0,
seg1.m4s
#EXT-X-ENDLIST
"#;

    let parsed_media = parse_m3u8(media_m3u8, "https://media.example.com/hls/video/2160p.m3u8")
        .expect("parse media");
    let HlsPlaylist::Media(media) = parsed_media else {
        panic!("expected Media playlist");
    };
    assert!(!media.is_live);
    assert_eq!(media.media_sequence, 10);
    assert_eq!(media.segments.len(), 2);
    assert!((media.total_duration_secs - 11.5).abs() < 1e-6);
    assert_eq!(
        media.segments[0].init_segment.as_ref().unwrap().uri,
        "https://media.example.com/hls/video/init.mp4"
    );
    assert_eq!(
        media.encryption.as_ref().unwrap().method,
        "AES-128"
    );
    assert_eq!(
        media.encryption.as_ref().unwrap().uri.as_deref(),
        Some("https://media.example.com/hls/video/keys/key.bin")
    );
    assert_eq!(media.segments[1].byte_range.unwrap().length, 1024);
    assert_eq!(media.segments[1].byte_range.unwrap().offset, 512);
}

async fn spawn_mock_http_server(routes: HashMap<String, (String, Vec<u8>)>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock http");
    let addr = listener.local_addr().expect("http addr");
    let routes = Arc::new(routes);

    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let routes = Arc::clone(&routes);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let first_line = req_str.lines().next().unwrap_or("");
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");

                // Support simple Range: bytes=start-end
                let range_hdr = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()));

                if let Some((ct, body)) = routes.get(path) {
                    if let Some(rh) = range_hdr {
                        if let Some(spec) = rh.strip_prefix("bytes=") {
                            if let Some((s, e)) = spec.split_once('-') {
                                let start: usize = s.parse().unwrap_or(0);
                                let end: usize = e.parse().unwrap_or(body.len().saturating_sub(1));
                                let slice = &body[start..=end.min(body.len().saturating_sub(1))];
                                let hdr = format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    slice.len()
                                );
                                let _ = stream.write_all(hdr.as_bytes()).await;
                                let _ = stream.write_all(slice).await;
                                return;
                            }
                        }
                    }

                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(hdr.as_bytes()).await;
                    let _ = stream.write_all(body).await;
                } else {
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                }
            });
        }
    });

    addr
}

#[tokio::test]
async fn hls_concurrent_download_and_resume_skip() {
    let temp_dir = temp_test_dir("hls_dl");
    let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1500000,RESOLUTION=1280x720\n720p.m3u8\n";
    let media = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4.0,\nseg0.m4s\n#EXTINF:4.0,\nseg1.m4s\n#EXTINF:4.0,\nseg2.m4s\n#EXT-X-ENDLIST\n";

    let mut routes = HashMap::new();
    routes.insert(
        "/master.m3u8".into(),
        ("application/vnd.apple.mpegurl".into(), master.as_bytes().to_vec()),
    );
    routes.insert(
        "/720p.m3u8".into(),
        ("application/vnd.apple.mpegurl".into(), media.as_bytes().to_vec()),
    );
    routes.insert("/init.mp4".into(), ("video/mp4".into(), b"INIT_BOX".to_vec()));
    routes.insert("/seg0.m4s".into(), ("video/mp4".into(), b"SEG_ZERO".to_vec()));
    routes.insert("/seg1.m4s".into(), ("video/mp4".into(), b"SEG_ONE!".to_vec()));
    routes.insert("/seg2.m4s".into(), ("video/mp4".into(), b"SEG_TWO!".to_vec()));

    let addr = spawn_mock_http_server(routes).await;
    let url = format!("http://{addr}/master.m3u8");

    let mut cfg = HlsDownloadConfig::new(&temp_dir);
    cfg.concurrency = 3;
    cfg.request = HlsRequestConfig::default();

    let res = download_hls_url(&url, None, &cfg, CancellationToken::new())
        .await
        .expect("hls download");

    assert_eq!(res.init_segment_paths.len(), 1);
    assert_eq!(res.segment_paths.len(), 3);
    assert_eq!(res.skipped_cached_segments, 0);
    assert_eq!(std::fs::read(&res.init_segment_paths[0]).unwrap(), b"INIT_BOX");
    assert_eq!(std::fs::read(&res.segment_paths[0]).unwrap(), b"SEG_ZERO");
    assert_eq!(std::fs::read(&res.segment_paths[1]).unwrap(), b"SEG_ONE!");
    assert_eq!(std::fs::read(&res.segment_paths[2]).unwrap(), b"SEG_TWO!");

    // Re-run with same temp_dir: all 4 resources (1 init + 3 segments) should be skipped via cache!
    let res_cached = download_hls_url(&url, None, &cfg, CancellationToken::new())
        .await
        .expect("hls resume download");
    assert_eq!(res_cached.skipped_cached_segments, 4);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

// ---------------------------------------------------------------------------
// 4. DASH (.mpd) Parsing & Concurrent Dual-Track Download Tests
// ---------------------------------------------------------------------------

#[test]
fn dash_mpd_parsing_template_timeline_and_baseurl() {
    assert_eq!(parse_iso8601_duration("PT1H2M3.5S"), Some(3723.5));
    assert_eq!(parse_iso8601_duration("PT45S"), Some(45.0));

    let mpd = r#"<?xml version="1.0" encoding="UTF-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT12S">
  <BaseURL>media/</BaseURL>
  <Period id="p0" duration="PT12S">
    <AdaptationSet id="1" contentType="video" mimeType="video/mp4">
      <SegmentTemplate timescale="1000" initialization="$RepresentationID$/init.mp4" media="$RepresentationID$/seg-$Number%03d$-$Time$.m4s" startNumber="1">
        <SegmentTimeline>
          <S t="0" d="4000" r="2"/>
        </SegmentTimeline>
      </SegmentTemplate>
      <Representation id="1080p" bandwidth="5000000" width="1920" height="1080" codecs="avc1.640028"/>
      <Representation id="720p" bandwidth="2500000" width="1280" height="720" codecs="avc1.4d401f"/>
    </AdaptationSet>
    <AdaptationSet id="2" contentType="audio" mimeType="audio/mp4" lang="en">
      <SegmentTemplate timescale="1000" duration="4000" startNumber="1" initialization="audio/init.mp4" media="audio/chunk-$Number$.m4s"/>
      <Representation id="aud-128" bandwidth="128000" codecs="mp4a.40.2"/>
    </AdaptationSet>
  </Period>
</MPD>"#;

    let manifest = parse_mpd(mpd, "https://cdn.example.com/vod/manifest.mpd").expect("parse mpd");
    assert!(!manifest.is_live);
    assert_eq!(manifest.duration_secs, Some(12.0));

    let v1080 = manifest.find_representation("1080p").expect("1080p rep");
    assert_eq!(
        v1080.init_url.as_deref(),
        Some("https://cdn.example.com/vod/media/1080p/init.mp4")
    );
    assert_eq!(v1080.segments.len(), 3);
    assert_eq!(
        v1080.segments[0].uri,
        "https://cdn.example.com/vod/media/1080p/seg-001-0.m4s"
    );
    assert_eq!(
        v1080.segments[1].uri,
        "https://cdn.example.com/vod/media/1080p/seg-002-4000.m4s"
    );
    assert_eq!(
        v1080.segments[2].uri,
        "https://cdn.example.com/vod/media/1080p/seg-003-8000.m4s"
    );

    let aud = manifest.find_representation("aud-128").expect("audio rep");
    assert_eq!(aud.kind, MediaTrackKind::Audio);
    assert_eq!(aud.segments.len(), 3);
    assert_eq!(
        aud.segments[2].uri,
        "https://cdn.example.com/vod/media/audio/chunk-3.m4s"
    );

    let stream = manifest.to_stream_info("https://cdn.example.com/vod/manifest.mpd");
    assert_eq!(stream.protocol, Protocol::Dash);
    assert_eq!(stream.variants.len(), 2);
    assert_eq!(stream.audio_tracks.len(), 1);
    assert_eq!(stream.variants[0].id, "1080p");

    // Also verify SegmentList parsing
    let mpd_list = r#"<MPD type="static" mediaPresentationDuration="PT6S">
  <Period>
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <Representation id="v1" bandwidth="1000000" width="640" height="360">
        <SegmentList>
          <Initialization sourceURL="init.mp4"/>
          <SegmentURL media="part1.m4s"/>
          <SegmentURL media="part2.m4s"/>
        </SegmentList>
      </Representation>
    </AdaptationSet>
  </Period>
</MPD>"#;
    let parsed_list = parse_mpd(mpd_list, "https://cdn.example.com/list/manifest.mpd").expect("parse segment list mpd");
    let v1 = parsed_list.find_representation("v1").unwrap();
    assert_eq!(
        v1.init_url.as_deref(),
        Some("https://cdn.example.com/list/init.mp4")
    );
    assert_eq!(v1.segments.len(), 2);
    assert_eq!(v1.segments[1].uri, "https://cdn.example.com/list/part2.m4s");
}

#[tokio::test]
async fn dash_concurrent_dual_track_download() {
    let temp_dir = temp_test_dir("dash_dl");
    let mut routes = HashMap::new();
    routes.insert("/v/init.mp4".into(), ("video/mp4".into(), b"V_INIT|".to_vec()));
    routes.insert("/v/1.m4s".into(), ("video/mp4".into(), b"V_1|".to_vec()));
    routes.insert("/v/2.m4s".into(), ("video/mp4".into(), b"V_2".to_vec()));
    routes.insert("/a/init.mp4".into(), ("audio/mp4".into(), b"A_INIT|".to_vec()));
    routes.insert("/a/1.m4s".into(), ("audio/mp4".into(), b"A_1".to_vec()));

    let addr = spawn_mock_http_server(routes).await;
    let mpd = r#"<MPD type="static" mediaPresentationDuration="PT8S">
  <Period>
    <AdaptationSet contentType="video" mimeType="video/mp4">
      <SegmentTemplate timescale="1000" initialization="v/init.mp4" media="v/$Number$.m4s">
        <SegmentTimeline><S t="0" d="4000" r="1"/></SegmentTimeline>
      </SegmentTemplate>
      <Representation id="v720" bandwidth="2000000" width="1280" height="720"/>
    </AdaptationSet>
    <AdaptationSet contentType="audio" mimeType="audio/mp4">
      <SegmentTemplate timescale="1000" duration="8000" initialization="a/init.mp4" media="a/$Number$.m4s"/>
      <Representation id="a128" bandwidth="128000"/>
    </AdaptationSet>
  </Period>
</MPD>"#
        .to_string();

    let manifest = parse_mpd(&mpd, &format!("http://{addr}/manifest.mpd")).expect("parse mpd");
    let v_rep = manifest.best_video_representation().expect("best video");
    let a_rep = manifest.best_audio_representation().expect("best audio");

    let cfg = DashDownloadConfig::new(&temp_dir);
    let dual = download_dash_tracks(v_rep, Some(a_rep), &cfg, CancellationToken::new())
        .await
        .expect("download dash tracks");

    let v_assembled = dual.video.assembled_track_path.expect("video assembled");
    let a_assembled = dual
        .audio
        .expect("audio result")
        .assembled_track_path
        .expect("audio assembled");

    assert_eq!(std::fs::read(v_assembled).unwrap(), b"V_INIT|V_1|V_2");
    assert_eq!(std::fs::read(a_assembled).unwrap(), b"A_INIT|A_1");

    let _ = std::fs::remove_dir_all(&temp_dir);
}

// ---------------------------------------------------------------------------
// 5. FFmpeg Detection & Synthetic Remux Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn ffmpeg_detection_and_synthetic_remux() {
    // Missing custom path must return graceful MediaError
    let missing = PathBuf::from("/nonexistent/ddm/ffmpeg_missing_bin");
    let err = detect_ffmpeg(Some(&missing)).expect_err("missing custom ffmpeg must error");
    assert!(matches!(err, DdmError::MediaError(_)));

    let Some(ffmpeg) = find_ffmpeg(None) else {
        // Environment without ffmpeg still passes graceful-error check above.
        return;
    };

    let version = ffmpeg_version(&ffmpeg).await.expect("ffmpeg version");
    assert!(version.to_ascii_lowercase().contains("ffmpeg"));

    let temp_dir = temp_test_dir("ffmpeg_remux");

    // Generate two synthetic MPEG-TS segments (0.5s each)
    let ts1 = temp_dir.join("seg1.ts");
    let ts2 = temp_dir.join("seg2.ts");
    for ts in [&ts1, &ts2] {
        let out = tokio::process::Command::new(&ffmpeg)
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=160x120:d=0.5",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=0.5",
                "-c:v",
                "mpeg2video",
                "-c:a",
                "aac",
                ts.to_str().unwrap(),
            ])
            .output()
            .await
            .expect("generate ts");
        assert!(out.status.success(), "ffmpeg synthetic ts failed");
    }

    // 1. HLS concat remux
    let hls_mp4 = temp_dir.join("hls_merged.mp4");
    concat_hls_segments(Some(&ffmpeg), &[ts1, ts2], &hls_mp4)
        .await
        .expect("concat hls segments");
    assert!(std::fs::metadata(&hls_mp4).unwrap().len() > 1000);

    // 2. Separate video + audio muxing
    let v_only = temp_dir.join("video.mp4");
    let a_only = temp_dir.join("audio.m4a");
    let out_v = tokio::process::Command::new(&ffmpeg)
        .args([
            "-y",
            "-i",
            hls_mp4.to_str().unwrap(),
            "-an",
            "-c:v",
            "copy",
            v_only.to_str().unwrap(),
        ])
        .output()
        .await
        .unwrap();
    assert!(out_v.status.success());

    extract_audio(Some(&ffmpeg), &hls_mp4, &a_only, AudioFormat::Copy)
        .await
        .expect("extract audio copy");
    assert!(std::fs::metadata(&a_only).unwrap().len() > 500);

    let muxed = temp_dir.join("dash_muxed.mp4");
    mux_video_audio(Some(&ffmpeg), &v_only, &a_only, &muxed)
        .await
        .expect("mux video and audio");
    assert!(std::fs::metadata(&muxed).unwrap().len() > 1000);

    // 3. Extract WAV audio
    let wav = temp_dir.join("out.wav");
    extract_audio(Some(&ffmpeg), &muxed, &wav, AudioFormat::Wav)
        .await
        .expect("extract wav");
    assert!(std::fs::metadata(&wav).unwrap().len() > 1000);

    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn hls_origin_derivation_and_origin_only_referer_retry_on_404() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let seen_referers = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen_origins = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let seen_ref_srv = Arc::clone(&seen_referers);
    let seen_org_srv = Arc::clone(&seen_origins);

    let server = tokio::spawn(async move {
        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nseg0.ts\n#EXT-X-ENDLIST\n";
        while let Ok((mut stream, _)) = listener.accept().await {
            let seen_ref_srv = Arc::clone(&seen_ref_srv);
            let seen_org_srv = Arc::clone(&seen_org_srv);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let path = req_str
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let referer = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("referer:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_default();
                let origin = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("origin:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_default();

                seen_ref_srv.lock().unwrap().push(referer.clone());
                seen_org_srv.lock().unwrap().push(origin.clone());

                // Anti-hotlink CDN requires Origin == http://player.example:8443 and origin-only Referer!
                if origin != "http://player.example:8443" || referer != "http://player.example:8443/" {
                    let _ = stream
                        .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                }

                let body = match path {
                    "/sublist_2.txt" => media.as_bytes().to_vec(),
                    "/seg0.ts" => b"TS_PAYLOAD_OK".to_vec(),
                    _ => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            });
        }
    });

    // 1. fetch_playlist retries with origin-only Referer on 404 and derives Origin automatically
    let req_cfg = HlsRequestConfig {
        referer: Some("http://player.example:8443/embed/8M1AhsMLqy0".to_string()),
        ..Default::default()
    };
    let client = reqwest::Client::new();
    let pl = fetch_playlist(&client, &format!("http://{addr}/sublist_2.txt"), &req_cfg)
        .await
        .expect("fetch_playlist should succeed after origin-only referer retry");
    assert!(matches!(pl, HlsPlaylist::Media(ref m) if m.segments.len() == 1));

    let refs = seen_referers.lock().unwrap().clone();
    assert_eq!(
        refs,
        vec![
            "http://player.example:8443/embed/8M1AhsMLqy0".to_string(),
            "http://player.example:8443/".to_string(),
        ]
    );
    let orgs = seen_origins.lock().unwrap().clone();
    assert_eq!(
        orgs,
        vec![
            "http://player.example:8443".to_string(),
            "http://player.example:8443".to_string(),
        ]
    );

    // 2. download_hls_tracks carries the working origin-only Referer through to segments too
    let temp_dir = temp_test_dir("hls_origin_retry");
    let mut dl_cfg = HlsDownloadConfig::new(&temp_dir);
    dl_cfg.max_retries = 0;
    dl_cfg.request = req_cfg;

    let res = download_hls_tracks(
        &format!("http://{addr}/sublist_2.txt"),
        None,
        None,
        &dl_cfg,
        CancellationToken::new(),
    )
    .await
    .expect("download_hls_tracks should succeed with origin-only referer fallback");
    assert_eq!(res.video.segment_paths.len(), 1);
    assert_eq!(
        std::fs::read(&res.video.segment_paths[0]).unwrap(),
        b"TS_PAYLOAD_OK"
    );

    server.abort();
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn hls_cached_playlist_fallback_when_playlist_returns_404() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");

    let server = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = match stream.read(&mut buf).await {
                    Ok(n) if n > 0 => n,
                    _ => return,
                };
                let req_str = String::from_utf8_lossy(&buf[..n]);
                let path = req_str
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or("/");
                let origin = req_str
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("origin:"))
                    .and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))
                    .unwrap_or_default();

                // Playlists ALWAYS return 404 (simulating single-use/strict playlist endpoint),
                // while segments succeed when iframe Origin is present.
                if origin != "https://rapidrame.example" {
                    let _ = stream
                        .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .await;
                    return;
                }

                let body = match path {
                    "/hls/v_seg0.jpg" => b"VIDEO_0|".to_vec(),
                    "/hls/a_seg0.txt" => b"AUDIO_0".to_vec(),
                    _ => {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                };
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            });
        }
    });

    let temp_dir = temp_test_dir("hls_cached_fallback");
    let mut dl_cfg = HlsDownloadConfig::new(&temp_dir);
    dl_cfg.max_retries = 0;
    dl_cfg.request.referer = Some("https://rapidrame.example/embed/42".to_string());
    dl_cfg.cached_playlist_text =
        Some("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nv_seg0.jpg\n#EXT-X-ENDLIST\n".to_string());
    dl_cfg.cached_audio_playlist_text =
        Some("#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\na_seg0.txt\n#EXT-X-ENDLIST\n".to_string());

    let dual = download_hls_tracks(
        &format!("http://{addr}/hls/sublist_2.txt?s=1"),
        Some(&format!("http://{addr}/hls/sublist_aud1.txt?s=1")),
        None,
        &dl_cfg,
        CancellationToken::new(),
    )
    .await
    .expect("cached #EXTM3U fallback should succeed when playlists return 404");

    assert_eq!(dual.video.segment_paths.len(), 1);
    assert_eq!(std::fs::read(&dual.video.segment_paths[0]).unwrap(), b"VIDEO_0|");
    let audio_res = dual.audio.expect("audio download result");
    assert_eq!(audio_res.segment_paths.len(), 1);
    assert_eq!(std::fs::read(&audio_res.segment_paths[0]).unwrap(), b"AUDIO_0");

    server.abort();
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[tokio::test]
async fn embed_subtitles_into_mp4_embeds_webvtt_and_srt_as_mov_text() {
    let Some(ffmpeg) = find_ffmpeg(None) else {
        eprintln!("skipping ffmpeg subtitle embed test: ffmpeg not installed");
        return;
    };

    let temp_dir = temp_test_dir("ffmpeg_subtitles");
    let mp4_path = temp_dir.join("sample.mp4");
    let staging_path = temp_dir.join("sample.subtmp.mp4");

    let gen = tokio::process::Command::new(&ffmpeg)
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=160x120:d=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            mp4_path.to_str().unwrap(),
        ])
        .output()
        .await
        .expect("generate synthetic mp4");
    assert!(gen.status.success(), "ffmpeg synthetic mp4 failed");
    let original_bytes = std::fs::read(&mp4_path).unwrap();

    let vtt_path = temp_dir.join("sample.tr.vtt");
    std::fs::write(
        &vtt_path,
        "WEBVTT\n\n00:00:00.000 --> 00:00:00.900\nMerhaba dünya\n",
    )
    .unwrap();

    let srt_path = temp_dir.join("sample.en.srt");
    std::fs::write(
        &srt_path,
        "1\n00:00:00,000 --> 00:00:00,900\nHello world\n",
    )
    .unwrap();

    let subs = vec![
        SubtitleFile {
            path: vtt_path.clone(),
            language: Some("tr".to_string()),
            title: Some("Türkçe".to_string()),
        },
        SubtitleFile {
            path: srt_path.clone(),
            language: Some("en-US".to_string()),
            title: Some("English".to_string()),
        },
    ];

    embed_subtitles_into_mp4(&mp4_path, &subs, &staging_path)
        .await
        .expect("embed_subtitles_into_mp4 should succeed");
    assert!(mp4_path.exists());
    assert!(!staging_path.exists(), "staging file should be atomically moved");
    let embedded_bytes = std::fs::read(&mp4_path).unwrap();
    assert!(!embedded_bytes.is_empty());

    // Inspect muxed MP4 streams with ffmpeg -i
    let inspect = tokio::process::Command::new(&ffmpeg)
        .args(["-i", mp4_path.to_str().unwrap()])
        .output()
        .await
        .expect("inspect embedded mp4");
    let stderr = String::from_utf8_lossy(&inspect.stderr);
    assert!(
        stderr.contains("Subtitle: mov_text"),
        "expected mov_text subtitle stream in ffmpeg output, got:\n{stderr}"
    );
    assert!(
        stderr.contains("(tur)") && stderr.contains("(eng)"),
        "expected ISO-639-2 tur & eng language tags in ffmpeg output, got:\n{stderr}"
    );

    // Failure case: invalid/missing subtitle must leave original MP4 untouched
    let bad_subs = vec![SubtitleFile {
        path: temp_dir.join("does_not_exist.vtt"),
        language: Some("tr".to_string()),
        title: None,
    }];
    let err = embed_subtitles_into_mp4(&mp4_path, &bad_subs, &staging_path).await;
    assert!(err.is_err());
    assert!(!staging_path.exists());
    assert_eq!(std::fs::read(&mp4_path).unwrap(), embedded_bytes);
    assert_ne!(original_bytes.len(), 0);

    let _ = std::fs::remove_dir_all(&temp_dir);
}
