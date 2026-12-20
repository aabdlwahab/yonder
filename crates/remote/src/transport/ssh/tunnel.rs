//! A local port that `ssh` forwards to an address the machine can reach.
//!
//! The tunnel dials the machine the same way a project connection does: on
//! the network the user chose for it, or else on the first of its addresses
//! that answers. It never prompts, so the machine must accept a key.

use super::{
    SshConnectionOptions,
    address::{self, Address},
};
use anyhow::{Context as _, Result, anyhow};
use futures::AsyncReadExt as _;
use gpui::BackgroundExecutor;
use std::time::{Duration, Instant};
use util::command::{Child, Stdio};

/// How long `ssh` may take to log in and start forwarding.
const OPEN_TIMEOUT: Duration = Duration::from_secs(20);
const POLL_INTERVAL: Duration = Duration::from_millis(150);

/// A running `ssh -L` forward. Dropping it stops `ssh`.
pub struct SshTunnel {
    port: u16,
    via: String,
    process: Child,
}

impl SshTunnel {
    /// The local port, on 127.0.0.1, that reaches the target.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Which of the machine's addresses the tunnel goes through.
    pub fn via(&self) -> &str {
        &self.via
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.process.try_status(), Ok(None))
    }
}

/// Forwards a free local port to `target` (`host:port` as the machine sees
/// it) through `options`, on `route` when one is chosen.
pub async fn open_ssh_tunnel(
    options: &SshConnectionOptions,
    route: Option<&str>,
    target: &str,
    executor: &BackgroundExecutor,
) -> Result<SshTunnel> {
    let addresses = address::addresses(options);
    let order = match route.and_then(|route| address::route_order(&addresses, route)) {
        Some(order) => order,
        None if addresses.len() > 1 => address::order_addresses(&addresses, executor).await,
        None => vec![0],
    };
    let mut failures = Vec::new();
    for index in order {
        let address = &addresses[index];
        match open_one(address, target, executor).await {
            Ok(tunnel) => {
                log::info!(
                    "ssh tunnel to {target} via {} on 127.0.0.1:{}",
                    tunnel.via,
                    tunnel.port
                );
                return Ok(tunnel);
            }
            Err(error) => {
                log::warn!(
                    "ssh tunnel to {target} via {}: {error:#}",
                    address.describe()
                );
                failures.push(format!("{}: {error:#}", address.describe()));
            }
        }
    }
    Err(anyhow!(
        "no address of {} could forward to {target}. {}",
        options.connection_string(),
        failures.join("; ")
    ))
}

async fn open_one(
    address: &Address,
    target: &str,
    executor: &BackgroundExecutor,
) -> Result<SshTunnel> {
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))
        .and_then(|listener| listener.local_addr())
        .context("finding a free local port")?
        .port();
    let mut options = address.options.clone();
    // The tunnel's own forward is the only one; the machine's configured
    // forwards belong to its project connection.
    options.port_forwards = None;
    let mut command = util::command::new_command("ssh");
    command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .args(tunnel_args(&options, port, target));
    let mut process = command.spawn().context("starting ssh")?;

    let started = Instant::now();
    loop {
        if let Some(status) = process.try_status()? {
            let mut output = String::new();
            if let Some(mut stderr) = process.stderr.take() {
                stderr.read_to_string(&mut output).await.ok();
            }
            let output = output.trim();
            anyhow::bail!(
                "ssh exited ({status}){}",
                if output.is_empty() {
                    String::new()
                } else {
                    format!(": {output}")
                }
            );
        }
        if smol::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            return Ok(SshTunnel {
                port,
                via: address.describe(),
                process,
            });
        }
        if started.elapsed() > OPEN_TIMEOUT {
            process.kill().ok();
            anyhow::bail!("ssh didn't start forwarding within {OPEN_TIMEOUT:?}");
        }
        executor.timer(POLL_INTERVAL).await;
    }
}

fn tunnel_args(options: &SshConnectionOptions, port: u16, target: &str) -> Vec<String> {
    let mut args = options.additional_args();
    args.extend(
        [
            "-N",
            "-o",
            "BatchMode=yes",
            "-o",
            "ExitOnForwardFailure=yes",
            "-o",
            "ServerAliveInterval=15",
            "-o",
            "ServerAliveCountMax=3",
            "-o",
            "ControlMaster=no",
            "-o",
            "ControlPath=none",
            "-o",
            "LogLevel=ERROR",
        ]
        .map(str::to_string),
    );
    args.push(format!("-L127.0.0.1:{port}:{target}"));
    args.extend(options.ssh_destination_args());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tunnel_args_forward_one_local_port_and_never_prompt() {
        let options = SshConnectionOptions {
            host: "172.17.21.106".into(),
            username: Some("ayasser".to_string()),
            args: Some(vec![
                "-o".to_string(),
                "HostKeyAlias=172.17.21.106".to_string(),
            ]),
            ..Default::default()
        };
        let args = tunnel_args(&options, 50123, "100.80.18.21:7766");
        assert_eq!(&args[..2], ["-o", "HostKeyAlias=172.17.21.106"]);
        assert!(args.contains(&"BatchMode=yes".to_string()));
        assert!(args.contains(&"-L127.0.0.1:50123:100.80.18.21:7766".to_string()));
        assert_eq!(
            &args[args.len() - 4..],
            ["-l", "ayasser", "--", "172.17.21.106"]
        );
    }
}
