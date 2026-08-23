//! A TCP health probe for an image with no shell.
//!
//! # Why this exists
//!
//! A platform that probes a container from outside — Kubernetes, Azure
//! Container Apps, ECS — needs nothing in the image. **Compose does**: its
//! `healthcheck` runs a command *inside* the container, and a distroless or
//! scratch image has no shell, no `curl`, no `nc`, and no Python to write
//! the four-line socket script with.
//!
//! This is the smallest thing that closes the gap: one static binary, built
//! by the same toolchain as the service, copied in beside it. It depends on
//! nothing but `std`.
//!
//! ```dockerfile
//! COPY --from=builder /target/release/health-probe /health-probe
//! HEALTHCHECK --interval=10s --timeout=3s CMD ["/health-probe"]
//! ```
//!
//! # Usage
//!
//! ```text
//! health-probe                  # HEALTH_CHECK_HOST/PORT, or 127.0.0.1:9000
//! health-probe 9000             # a port
//! health-probe 10.0.0.4:9000    # a whole address
//! ```
//!
//! It connects to `127.0.0.1` by default: the probe runs *inside* the
//! container, so loopback is right even when the listener binds `0.0.0.0`.
//!
//! | Variable | Default |
//! |---|---|
//! | `HEALTH_CHECK_HOST` | `127.0.0.1` |
//! | `HEALTH_CHECK_PORT` | `9000` |
//! | `HEALTH_CHECK_TIMEOUT_MS` | `1500` |
//!
//! An argument beats a variable. Exits 0 when the connection succeeds and 1
//! otherwise, which is what a Compose healthcheck reads; the reason goes to
//! stderr, so `docker inspect`'s health log carries it rather than an empty
//! failure.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::process::ExitCode;
use std::time::Duration;

/// How long to wait for the connection, when nothing says otherwise.
///
/// Deliberately under two seconds: a health check that takes longer than
/// its own interval is a health check that overlaps itself.
const DEFAULT_TIMEOUT: Duration = Duration::from_millis(1500);

fn main() -> ExitCode {
    let timeout = env_value("HEALTH_CHECK_TIMEOUT_MS")
        .and_then(|value| value.parse::<u64>().ok())
        .map_or(DEFAULT_TIMEOUT, Duration::from_millis);

    let address = match resolve() {
        Ok(address) => address,
        Err(reason) => {
            eprintln!("health-probe: {reason}");
            return ExitCode::FAILURE;
        }
    };

    match TcpStream::connect_timeout(&address, timeout) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("health-probe: {address} is not accepting connections: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Work out what to connect to, from the argument or the environment.
fn resolve() -> Result<SocketAddr, String> {
    let host = env_value("HEALTH_CHECK_HOST")
        .unwrap_or_else(|| tcp_health_check::DEFAULT_HOST.to_string());

    let target = match std::env::args().nth(1) {
        // A bare port, which is the common case.
        Some(argument) if argument.parse::<u16>().is_ok() => format!("{host}:{argument}"),
        // Anything else is taken as a whole address.
        Some(argument) => argument,
        None => {
            let port = env_value("HEALTH_CHECK_PORT")
                .and_then(|value| value.parse::<u16>().ok())
                .unwrap_or(tcp_health_check::DEFAULT_PORT);
            format!("{host}:{port}")
        }
    };

    // Resolution rather than `parse`, so a name works as well as an address
    // — a Compose service probing a sidecar by its service name.
    target
        .to_socket_addrs()
        .map_err(|error| format!("{target} could not be resolved: {error}"))?
        .next()
        .ok_or_else(|| format!("{target} resolved to no address"))
}

/// A variable's value, treating blank as absent.
///
/// A templated container definition whose source was empty produces
/// `HEALTH_CHECK_PORT=`, and reading that as a value fails the probe for a
/// reason nobody can see in the definition.
fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
