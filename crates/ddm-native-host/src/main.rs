//! Browser Native Messaging host binary for Dolphin Download Manager.

mod host;
mod manifest;

use anyhow::{bail, Context, Result};
use ddm_ipc::IpcClient;
use manifest::{install_manifests, uninstall_manifests, BrowserKind, InstallOptions};
use std::io::{stdin, stdout};
use std::path::PathBuf;

enum Command {
    RunHost,
    Install(InstallOptions),
    Uninstall(Vec<BrowserKind>),
    Help,
    Version,
}

fn parse_args<I>(args: I) -> Result<Command>
where
    I: IntoIterator<Item = String>,
{
    let mut iter = args.into_iter().peekable();
    let mut install = false;
    let mut uninstall = false;
    let mut browsers = Vec::new();
    let mut chrome_ids = Vec::new();
    let mut firefox_ids = Vec::new();
    let mut binary_path: Option<PathBuf> = None;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Command::Help),
            "--version" | "-V" => return Ok(Command::Version),
            "--install" => install = true,
            "--uninstall" => uninstall = true,
            "--browser" => {
                let val = iter
                    .next()
                    .context("--browser requires a value (chrome, chromium, brave, edge, firefox, all)")?;
                for part in val.split(',') {
                    if part.trim().eq_ignore_ascii_case("all") {
                        browsers.extend_from_slice(BrowserKind::all());
                    } else if let Some(b) = BrowserKind::from_str_name(part) {
                        browsers.push(b);
                    } else {
                        bail!("unknown browser '{part}'");
                    }
                }
            }
            "--chrome-id" => {
                let val = iter.next().context("--chrome-id requires an extension ID")?;
                chrome_ids.push(val);
            }
            "--firefox-id" => {
                let val = iter.next().context("--firefox-id requires an add-on ID")?;
                firefox_ids.push(val);
            }
            "--binary" => {
                let val = iter.next().context("--binary requires a file path")?;
                binary_path = Some(PathBuf::from(val));
            }
            _ => {
                // Chrome/Firefox pass the extension origin or manifest path as positional argv[1]
                // when launching the native host over stdio; ignore positional args in host mode.
            }
        }
    }

    if install && uninstall {
        bail!("cannot pass both --install and --uninstall");
    }

    if install {
        let resolved_bin = match binary_path {
            Some(p) => p,
            None => std::env::current_exe().context("failed to determine current executable path")?,
        };
        Ok(Command::Install(InstallOptions {
            browsers,
            binary_path: resolved_bin,
            chrome_ids,
            firefox_ids,
        }))
    } else if uninstall {
        Ok(Command::Uninstall(browsers))
    } else {
        Ok(Command::RunHost)
    }
}

fn print_help() {
    println!(
        "ddm-native-host {} — Dolphin Download Manager Native Messaging Host\n\
         \n\
         USAGE:\n\
           ddm-native-host [OPTIONS]\n\
         \n\
         OPTIONS:\n\
           --install                 Install Native Messaging host manifests for browsers\n\
           --uninstall               Remove Native Messaging host manifests\n\
           --browser <LIST>          Target browsers: chrome,chromium,brave,edge,firefox,all\n\
           --chrome-id <EXT_ID>      Allowed Chrome/Edge/Brave extension ID (repeatable)\n\
           --firefox-id <ADDON_ID>   Allowed Firefox add-on ID (repeatable)\n\
           --binary <PATH>           Override host binary path written into manifests\n\
           -h, --help                Print help information\n\
           -V, --version             Print version information",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() -> Result<()> {
    if std::env::var_os("RUST_LOG").is_some() {
        let _ = tracing_subscriber::fmt()
            .with_writer(std::io::stderr)
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .try_init();
    }

    match parse_args(std::env::args().skip(1))? {
        Command::Help => {
            print_help();
            Ok(())
        }
        Command::Version => {
            println!("ddm-native-host {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Install(opts) => {
            let installed = install_manifests(&opts)?;
            for item in installed {
                println!(
                    "Installed {} manifest -> {}",
                    item.browser.as_str(),
                    item.path.display()
                );
            }
            Ok(())
        }
        Command::Uninstall(browsers) => {
            let removed = uninstall_manifests(&browsers)?;
            if removed.is_empty() {
                println!("No Dolphin Native Messaging manifests found.");
            } else {
                for path in removed {
                    println!("Removed {}", path.display());
                }
            }
            Ok(())
        }
        Command::RunHost => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .context("failed to initialize tokio runtime")?;
            let client = IpcClient::new();
            let mut in_lock = stdin().lock();
            let mut out_lock = stdout().lock();
            host::run_stdio_loop(&mut in_lock, &mut out_lock, &client, rt.handle())?;
            Ok(())
        }
    }
}
