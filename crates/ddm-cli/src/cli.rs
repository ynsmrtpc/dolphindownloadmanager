//! Structured command-line parser for `ddm`.

use anyhow::{bail, Context, Result};
use ddm_core::{ChecksumAlgo, DownloadStatus};
use std::collections::HashMap;
use std::path::PathBuf;

/// Global CLI arguments plus selected subcommand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliArgs {
    pub db_path: Option<PathBuf>,
    pub command: CliCommand,
}

/// Supported `ddm` subcommands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Download {
        url: String,
        output_dir: Option<PathBuf>,
        filename: Option<String>,
        connections: Option<u16>,
        limit_kbps: Option<u64>,
        referer: Option<String>,
        cookie: Option<String>,
        user_agent: Option<String>,
        headers: HashMap<String, String>,
        checksum: Option<(ChecksumAlgo, String)>,
    },
    Probe {
        url: String,
        referer: Option<String>,
        cookie: Option<String>,
        user_agent: Option<String>,
        headers: HashMap<String, String>,
    },
    Batch {
        source: String,
        output_dir: Option<PathBuf>,
        connections: Option<u16>,
        limit_kbps: Option<u64>,
    },
    Grab {
        url: String,
        depth: u8,
        extensions: Vec<String>,
        output_dir: Option<PathBuf>,
        download: bool,
        same_domain: bool,
        max_files: usize,
    },
    Hls {
        url: String,
        output_file: Option<PathBuf>,
        concurrency: usize,
        quality: Option<String>,
        list_only: bool,
        referer: Option<String>,
        cookie: Option<String>,
        user_agent: Option<String>,
        headers: HashMap<String, String>,
    },
    List {
        status: Option<DownloadStatus>,
        limit: usize,
    },
    Status,
    Help,
    Version,
}

/// Parses `<algo>:<hex>` into `(ChecksumAlgo, normalized_hex)`.
pub fn parse_checksum_spec(spec: &str) -> Result<(ChecksumAlgo, String)> {
    let (algo_str, hex_str) = spec
        .split_once(':')
        .context("--checksum must be formatted as <md5|sha1|sha256>:<hex>")?;
    let algo = match algo_str.trim().to_ascii_lowercase().as_str() {
        "md5" => ChecksumAlgo::Md5,
        "sha1" => ChecksumAlgo::Sha1,
        "sha256" => ChecksumAlgo::Sha256,
        other => bail!("unsupported checksum algorithm '{other}' (expected md5, sha1, or sha256)"),
    };
    let hex = hex_str.trim().to_ascii_lowercase();
    if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("invalid hex digest in --checksum");
    }
    Ok((algo, hex))
}

fn parse_header_pair(raw: &str) -> Result<(String, String)> {
    let (k, v) = raw
        .split_once(':')
        .context("header must be formatted as 'Name: Value'")?;
    let key = k.trim();
    if key.is_empty() {
        bail!("header name cannot be empty");
    }
    Ok((key.to_string(), v.trim().to_string()))
}

/// Parses CLI arguments (excluding argv[0]).
pub fn parse_cli<I>(args: I) -> Result<CliArgs>
where
    I: IntoIterator<Item = String>,
{
    let raw: Vec<String> = args.into_iter().collect();
    if raw.is_empty() {
        return Ok(CliArgs {
            db_path: None,
            command: CliCommand::Help,
        });
    }

    let mut db_path: Option<PathBuf> = None;
    let mut rest = Vec::new();
    let mut i = 0usize;
    while i < raw.len() {
        if raw[i] == "--db" {
            let val = raw
                .get(i + 1)
                .context("--db requires a database file path")?;
            db_path = Some(PathBuf::from(val));
            i += 2;
        } else {
            rest.push(raw[i].clone());
            i += 1;
        }
    }

    if rest.is_empty() {
        return Ok(CliArgs {
            db_path,
            command: CliCommand::Help,
        });
    }

    let sub = rest[0].as_str();
    let tail = &rest[1..];

    let command = match sub {
        "-h" | "--help" | "help" => CliCommand::Help,
        "-V" | "--version" | "version" => CliCommand::Version,
        "download" | "dl" => parse_download(tail)?,
        "probe" => parse_probe(tail)?,
        "batch" => parse_batch(tail)?,
        "grab" => parse_grab(tail)?,
        "hls" => parse_hls(tail)?,
        "list" | "ls" => parse_list(tail)?,
        "status" => {
            if !tail.is_empty() {
                bail!("unexpected argument '{}' for `ddm status`", tail[0]);
            }
            CliCommand::Status
        }
        other => bail!("unknown subcommand '{other}'. Run `ddm --help` for usage."),
    };

    Ok(CliArgs { db_path, command })
}

fn parse_download(args: &[String]) -> Result<CliCommand> {
    let mut url: Option<String> = None;
    let mut output_dir = None;
    let mut filename = None;
    let mut connections = None;
    let mut limit_kbps = None;
    let mut referer = None;
    let mut cookie = None;
    let mut user_agent = None;
    let mut headers = HashMap::new();
    let mut checksum = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                output_dir = Some(PathBuf::from(next_val(args, &mut i, "-o/--output")?));
            }
            "--filename" => {
                filename = Some(next_val(args, &mut i, "--filename")?.to_string());
            }
            "-n" | "--connections" => {
                let v = next_val(args, &mut i, "-n/--connections")?;
                connections = Some(v.parse::<u16>().context("invalid connection count")?);
            }
            "--limit" => {
                let v = next_val(args, &mut i, "--limit")?;
                limit_kbps = Some(v.parse::<u64>().context("invalid --limit KB/s value")?);
            }
            "--referer" => {
                referer = Some(next_val(args, &mut i, "--referer")?.to_string());
            }
            "--cookie" => {
                cookie = Some(next_val(args, &mut i, "--cookie")?.to_string());
            }
            "--user-agent" | "-A" => {
                user_agent = Some(next_val(args, &mut i, "--user-agent")?.to_string());
            }
            "-H" | "--header" => {
                let (k, v) = parse_header_pair(next_val(args, &mut i, "-H/--header")?)?;
                headers.insert(k, v);
            }
            "--checksum" => {
                checksum = Some(parse_checksum_spec(next_val(args, &mut i, "--checksum")?)?);
            }
            arg if arg.starts_with('-') => bail!("unknown flag '{arg}' for `ddm download`"),
            pos => {
                if url.is_some() {
                    bail!("unexpected positional argument '{pos}'");
                }
                url = Some(pos.to_string());
            }
        }
        i += 1;
    }

    let url = url.context("`ddm download` requires a <url>")?;
    Ok(CliCommand::Download {
        url,
        output_dir,
        filename,
        connections,
        limit_kbps,
        referer,
        cookie,
        user_agent,
        headers,
        checksum,
    })
}

fn parse_probe(args: &[String]) -> Result<CliCommand> {
    let mut url = None;
    let mut referer = None;
    let mut cookie = None;
    let mut user_agent = None;
    let mut headers = HashMap::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--referer" => referer = Some(next_val(args, &mut i, "--referer")?.to_string()),
            "--cookie" => cookie = Some(next_val(args, &mut i, "--cookie")?.to_string()),
            "--user-agent" | "-A" => {
                user_agent = Some(next_val(args, &mut i, "--user-agent")?.to_string());
            }
            "-H" | "--header" => {
                let (k, v) = parse_header_pair(next_val(args, &mut i, "-H/--header")?)?;
                headers.insert(k, v);
            }
            arg if arg.starts_with('-') => bail!("unknown flag '{arg}' for `ddm probe`"),
            pos => {
                if url.is_some() {
                    bail!("unexpected positional argument '{pos}'");
                }
                url = Some(pos.to_string());
            }
        }
        i += 1;
    }

    Ok(CliCommand::Probe {
        url: url.context("`ddm probe` requires a <url>")?,
        referer,
        cookie,
        user_agent,
        headers,
    })
}

fn parse_batch(args: &[String]) -> Result<CliCommand> {
    let mut source = None;
    let mut output_dir = None;
    let mut connections = None;
    let mut limit_kbps = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                output_dir = Some(PathBuf::from(next_val(args, &mut i, "-o/--output")?));
            }
            "-n" | "--connections" => {
                connections = Some(
                    next_val(args, &mut i, "-n/--connections")?
                        .parse::<u16>()
                        .context("invalid connection count")?,
                );
            }
            "--limit" => {
                limit_kbps = Some(
                    next_val(args, &mut i, "--limit")?
                        .parse::<u64>()
                        .context("invalid --limit KB/s value")?,
                );
            }
            arg if arg.starts_with('-') => bail!("unknown flag '{arg}' for `ddm batch`"),
            pos => {
                if source.is_some() {
                    bail!("unexpected positional argument '{pos}'");
                }
                source = Some(pos.to_string());
            }
        }
        i += 1;
    }

    Ok(CliCommand::Batch {
        source: source.context("`ddm batch` requires <wildcard-url-or-file.txt-or-file.ef2>")?,
        output_dir,
        connections,
        limit_kbps,
    })
}

fn parse_grab(args: &[String]) -> Result<CliCommand> {
    let mut url = None;
    let mut depth: u8 = 1;
    let mut extensions = Vec::new();
    let mut output_dir = None;
    let mut download = false;
    let mut same_domain = true;
    let mut max_files: usize = 500;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--depth" | "-d" => {
                depth = next_val(args, &mut i, "--depth")?
                    .parse::<u8>()
                    .context("invalid --depth value")?;
            }
            "--ext" | "-e" => {
                let raw = next_val(args, &mut i, "--ext")?;
                for ext in raw.split(',') {
                    let clean = ext.trim().trim_start_matches('.').to_ascii_lowercase();
                    if !clean.is_empty() {
                        extensions.push(clean);
                    }
                }
            }
            "-o" | "--output" => {
                output_dir = Some(PathBuf::from(next_val(args, &mut i, "-o/--output")?));
                download = true;
            }
            "--download" => download = true,
            "--all-domains" => same_domain = false,
            "--max-files" => {
                max_files = next_val(args, &mut i, "--max-files")?
                    .parse::<usize>()
                    .context("invalid --max-files value")?;
            }
            arg if arg.starts_with('-') => bail!("unknown flag '{arg}' for `ddm grab`"),
            pos => {
                if url.is_some() {
                    bail!("unexpected positional argument '{pos}'");
                }
                url = Some(pos.to_string());
            }
        }
        i += 1;
    }

    Ok(CliCommand::Grab {
        url: url.context("`ddm grab` requires a <url>")?,
        depth,
        extensions,
        output_dir,
        download,
        same_domain,
        max_files,
    })
}

fn parse_hls(args: &[String]) -> Result<CliCommand> {
    let mut url = None;
    let mut output_file = None;
    let mut concurrency = 6usize;
    let mut quality = None;
    let mut list_only = false;
    let mut referer = None;
    let mut cookie = None;
    let mut user_agent = None;
    let mut headers = HashMap::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--output" => {
                output_file = Some(PathBuf::from(next_val(args, &mut i, "-o/--output")?));
            }
            "-n" | "--concurrency" => {
                concurrency = next_val(args, &mut i, "--concurrency")?
                    .parse::<usize>()
                    .context("invalid --concurrency value")?
                    .max(1);
            }
            "-q" | "--quality" => {
                quality = Some(next_val(args, &mut i, "--quality")?.to_string());
            }
            "--list" => list_only = true,
            "--referer" => referer = Some(next_val(args, &mut i, "--referer")?.to_string()),
            "--cookie" => cookie = Some(next_val(args, &mut i, "--cookie")?.to_string()),
            "--user-agent" | "-A" => {
                user_agent = Some(next_val(args, &mut i, "--user-agent")?.to_string());
            }
            "-H" | "--header" => {
                let (k, v) = parse_header_pair(next_val(args, &mut i, "-H/--header")?)?;
                headers.insert(k, v);
            }
            arg if arg.starts_with('-') => bail!("unknown flag '{arg}' for `ddm hls`"),
            pos => {
                if url.is_some() {
                    bail!("unexpected positional argument '{pos}'");
                }
                url = Some(pos.to_string());
            }
        }
        i += 1;
    }

    Ok(CliCommand::Hls {
        url: url.context("`ddm hls` requires an <m3u8-url>")?,
        output_file,
        concurrency,
        quality,
        list_only,
        referer,
        cookie,
        user_agent,
        headers,
    })
}

fn parse_list(args: &[String]) -> Result<CliCommand> {
    let mut status = None;
    let mut limit = 50usize;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--status" | "-s" => {
                let raw = next_val(args, &mut i, "--status")?;
                status = Some(
                    DownloadStatus::from_str_name(raw)
                        .with_context(|| format!("unknown download status '{raw}'"))?,
                );
            }
            "--limit" | "-n" => {
                limit = next_val(args, &mut i, "--limit")?
                    .parse::<usize>()
                    .context("invalid --limit value")?;
            }
            arg => bail!("unknown argument '{arg}' for `ddm list`"),
        }
        i += 1;
    }

    Ok(CliCommand::List { status, limit })
}

fn next_val<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str> {
    let next_idx = *i + 1;
    let val = args
        .get(next_idx)
        .with_context(|| format!("{flag} requires a value"))?;
    *i = next_idx;
    Ok(val.as_str())
}

pub fn print_help() {
    println!(
        "ddm {} — Dolphin Download Manager CLI\n\
         \n\
         USAGE:\n\
           ddm [--db <path>] <COMMAND> [OPTIONS]\n\
         \n\
         COMMANDS:\n\
           download <url>     Download a file using multi-segment HTTP/HTTPS engine\n\
                              Flags: -o <dir>, --filename <name>, -n <connections>,\n\
                                     --limit <kbps>, --referer <url>, --cookie <str>,\n\
                                     -A <ua>, -H <Name: Value>, --checksum <algo:hex>\n\
           probe <url>        Inspect URL size, range support, filename, and MIME type\n\
           batch <source>     Download wildcard URL, .txt URL list, or .ef2 file\n\
                              Flags: -o <dir>, -n <connections>, --limit <kbps>\n\
           grab <url>         Crawl site for downloadable files (Site Grabber)\n\
                              Flags: --depth <N>, --ext <mp4,pdf>, -o <dir>, --download\n\
           hls <m3u8-url>     Download & mux an HLS (.m3u8) stream via FFmpeg\n\
                              Flags: -o <file.mp4>, -n <concurrency>, -q <quality>, --list\n\
           list               List persisted downloads (--status <state>, --limit <N>)\n\
           status             Show active engine/IPC and database download summary\n\
           help               Print this help message",
        env!("CARGO_PKG_VERSION")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_download_with_all_flags() {
        let parsed = parse_cli(vec_args(&[
            "download",
            "https://example.com/archive.tar.gz",
            "-o",
            "/tmp/dl",
            "-n",
            "16",
            "--limit",
            "2048",
            "--referer",
            "https://example.com/",
            "--cookie",
            "a=1; b=2",
            "--checksum",
            "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        ]))
        .unwrap();

        match parsed.command {
            CliCommand::Download {
                url,
                output_dir,
                connections,
                limit_kbps,
                referer,
                cookie,
                checksum,
                ..
            } => {
                assert_eq!(url, "https://example.com/archive.tar.gz");
                assert_eq!(output_dir, Some(PathBuf::from("/tmp/dl")));
                assert_eq!(connections, Some(16));
                assert_eq!(limit_kbps, Some(2048));
                assert_eq!(referer.as_deref(), Some("https://example.com/"));
                assert_eq!(cookie.as_deref(), Some("a=1; b=2"));
                assert_eq!(checksum.unwrap().0, ChecksumAlgo::Sha256);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn parses_grab_hls_batch_list_and_status() {
        let grab = parse_cli(vec_args(&[
            "grab",
            "https://example.com/files/",
            "--depth",
            "3",
            "--ext",
            "mp4,.pdf",
        ]))
        .unwrap();
        assert!(matches!(
            grab.command,
            CliCommand::Grab {
                depth: 3,
                ref extensions,
                ..
            } if extensions == &vec!["mp4".to_string(), "pdf".to_string()]
        ));

        let hls = parse_cli(vec_args(&[
            "hls",
            "https://cdn.example.com/master.m3u8",
            "-o",
            "out.mp4",
            "-q",
            "1080",
        ]))
        .unwrap();
        assert!(matches!(
            hls.command,
            CliCommand::Hls {
                output_file: Some(_),
                quality: Some(_),
                ..
            }
        ));

        let batch = parse_cli(vec_args(&[
            "batch",
            "https://example.com/part_[01..05].zip",
            "-o",
            "/tmp/batch",
        ]))
        .unwrap();
        assert!(matches!(batch.command, CliCommand::Batch { .. }));

        let list = parse_cli(vec_args(&["list", "--status", "completed"])).unwrap();
        assert!(matches!(
            list.command,
            CliCommand::List {
                status: Some(DownloadStatus::Completed),
                ..
            }
        ));

        let status = parse_cli(vec_args(&["--db", "/tmp/test.db", "status"])).unwrap();
        assert_eq!(status.db_path, Some(PathBuf::from("/tmp/test.db")));
        assert_eq!(status.command, CliCommand::Status);
    }
}
