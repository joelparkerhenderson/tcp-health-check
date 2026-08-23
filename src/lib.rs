//! A TCP liveness listener that accepts a connection and closes it.
//!
//! Most container platforms probe a process by opening a TCP connection: a
//! successful connect means the process is alive and its runtime is
//! scheduling work. That is the whole contract. This listener accepts a
//! connection and immediately closes it, writing nothing and reading
//! nothing.
//!
//! An HTTP probe would be more informative, and would also mean every
//! background worker in an estate carried an HTTP stack for the sake of one
//! endpoint. This is the cheaper answer, and for a queue consumer with no
//! other server in it, it is the only one that does not add a dependency
//! tree to answer a question with one bit in it.
//!
//! # The probe binary
//!
//! A platform that probes from outside the container needs nothing else.
//! **Docker Compose and Podman Compose do**: `healthcheck` runs a command
//! *inside* the container, and a distroless or scratch image has no shell,
//! no `curl`, no `nc` and no Python to run one with.
//!
//! This crate ships `health-probe` for that gap: one static binary, built
//! by the toolchain you already have, copied in beside the service.
//!
//! ```dockerfile
//! COPY --from=builder /target/release/health-probe /health-probe
//! HEALTHCHECK CMD ["/health-probe"]
//! ```
//!
//! It depends on nothing but `std`. See its own documentation for the
//! arguments and environment variables it accepts.
//!
//! # Examples
//!
//! ```
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use tcp_health_check::HealthCheck;
//!
//! // Port 0 asks the operating system for a free one, which is what a test
//! // wants; a service passes its configured port.
//! let health = HealthCheck::start("127.0.0.1", 0).await?;
//!
//! // The probe: connect, and be closed.
//! let _probe = tokio::net::TcpStream::connect(health.local_address()).await?;
//!
//! health.stop().await;
//! # Ok(())
//! # }
//! ```

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::fmt;
use std::io;
use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::task::JoinHandle;

/// The address to bind when nothing is configured.
///
/// `127.0.0.1` rather than `0.0.0.0`, because that is the safe default on a
/// laptop. A container that is probed from outside must override it.
pub const DEFAULT_HOST: &str = "127.0.0.1";

/// The port to bind when nothing is configured.
///
/// Nothing about 9000 is special; it is high, memorable, and not in
/// `/etc/services`. Configure it rather than relying on it.
pub const DEFAULT_PORT: u16 = 9000;

/// How long [`HealthCheck::stop`] waits for the accept task to finish.
///
/// A stop is usually happening because a platform is already counting down
/// to `SIGKILL`, so this is short on purpose. Use
/// [`HealthCheck::stop_within`] to choose your own.
pub const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);

/// Why a health-check listener could not start.
///
/// Binding is the only thing that can fail, and it is reported rather than
/// swallowed: a container that cannot bind its health check will be killed
/// by the platform, and it should say why first.
#[derive(Debug)]
pub struct BindError {
    /// What was being bound, as `host:port`.
    pub address: String,
    /// The underlying failure.
    pub source: io::Error,
}

impl fmt::Display for BindError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "could not bind the health check listener to {}: {}",
            self.address, self.source
        )
    }
}

impl std::error::Error for BindError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// A running health-check listener.
///
/// Started with [`HealthCheck::start`] and stopped with
/// [`HealthCheck::stop`], or on drop. Dropping it aborts the accept task
/// rather than waiting for it, so a service that wants an orderly shutdown
/// calls `stop`.
///
/// # Examples
///
/// ```
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use tcp_health_check::HealthCheck;
///
/// let health = HealthCheck::start("127.0.0.1", 0).await?;
/// let address = health.local_address();
///
/// assert!(tokio::net::TcpStream::connect(address).await.is_ok());
/// health.stop().await;
/// assert!(tokio::net::TcpStream::connect(address).await.is_err());
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct HealthCheck {
    /// Where the listener actually bound, which differs from what was asked
    /// for when port 0 was requested.
    local_address: SocketAddr,
    /// The accept loop. Taken by `stop`, aborted by `drop`.
    accepting: Option<JoinHandle<()>>,
}

impl HealthCheck {
    /// Bind and begin accepting.
    ///
    /// Returns as soon as the socket is bound, so a service that starts its
    /// health check before its main loop reports healthy immediately rather
    /// than after whatever its first connection attempt costs.
    ///
    /// `SO_REUSEADDR` is set by tokio's listener, so a restart does not fail
    /// on a socket still in `TIME_WAIT`.
    ///
    /// # Errors
    ///
    /// [`BindError`] when the address cannot be bound — in practice, a port
    /// already in use or one the process may not have.
    pub async fn start(host: &str, port: u16) -> Result<Self, BindError> {
        let address = format!("{host}:{port}");
        let listener = TcpListener::bind(&address)
            .await
            .map_err(|source| BindError {
                address: address.clone(),
                source,
            })?;

        Self::from_listener(listener, address)
    }

    /// Bind a resolved address.
    ///
    /// For a caller that already has a [`SocketAddr`] and does not want it
    /// formatted into a string and parsed back.
    ///
    /// # Errors
    ///
    /// [`BindError`], as [`HealthCheck::start`].
    ///
    /// # Examples
    ///
    /// ```
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// use std::net::{Ipv4Addr, SocketAddr};
    /// use tcp_health_check::HealthCheck;
    ///
    /// let health = HealthCheck::start_at(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await?;
    /// health.stop().await;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn start_at(address: SocketAddr) -> Result<Self, BindError> {
        let listener = TcpListener::bind(address)
            .await
            .map_err(|source| BindError {
                address: address.to_string(),
                source,
            })?;

        Self::from_listener(listener, address.to_string())
    }

    /// Bind using [`DEFAULT_HOST`] and [`DEFAULT_PORT`] for anything not
    /// configured.
    ///
    /// An absent host or port resolves to the default rather than disabling
    /// the listener: "not configured" and "switched off" are different
    /// intentions, and only one of them should be expressible by leaving a
    /// variable out.
    ///
    /// # Errors
    ///
    /// [`BindError`], as [`HealthCheck::start`].
    ///
    /// # Examples
    ///
    /// ```
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// use tcp_health_check::HealthCheck;
    ///
    /// // Port 0 here only so the example does not fight whatever is on 9000.
    /// let health = HealthCheck::start_or_default(None, Some(0)).await?;
    /// assert_eq!(health.local_address().ip().to_string(), "127.0.0.1");
    /// health.stop().await;
    /// # Ok(())
    /// # }
    /// ```
    pub async fn start_or_default(
        host: Option<&str>,
        port: Option<u16>,
    ) -> Result<Self, BindError> {
        Self::start(host.unwrap_or(DEFAULT_HOST), port.unwrap_or(DEFAULT_PORT)).await
    }

    /// Spawn the accept loop over an already-bound listener.
    fn from_listener(listener: TcpListener, address: String) -> Result<Self, BindError> {
        let local_address = listener
            .local_addr()
            .map_err(|source| BindError { address, source })?;

        log_listening(local_address);

        let accepting = tokio::spawn(async move {
            accept_loop(listener).await;
        });

        Ok(Self {
            local_address,
            accepting: Some(accepting),
        })
    }

    /// Where the listener is bound.
    ///
    /// Worth having because `start` may have been asked for port 0, and a
    /// caller — a test especially — needs to know what it got.
    #[must_use]
    pub const fn local_address(&self) -> SocketAddr {
        self.local_address
    }

    /// Stop accepting and wait for the accept task to finish.
    ///
    /// Waits at most [`DEFAULT_SHUTDOWN_TIMEOUT`].
    pub async fn stop(self) {
        self.stop_within(DEFAULT_SHUTDOWN_TIMEOUT).await;
    }

    /// Stop accepting, waiting at most `timeout`.
    ///
    /// A task that has not finished by then is abandoned rather than
    /// holding up a shutdown the platform is already counting down.
    pub async fn stop_within(mut self, timeout: Duration) {
        let Some(accepting) = self.accepting.take() else {
            return;
        };

        accepting.abort();

        match tokio::time::timeout(timeout, accepting).await {
            // The expected path: aborted, so the join reports cancellation.
            Ok(Err(error)) if error.is_cancelled() => {}
            Ok(Ok(())) => {}
            Ok(Err(error)) => log_ended_badly(&error),
            Err(_) => log_did_not_stop(timeout),
        }

        log_stopped(self.local_address);
    }
}

impl Drop for HealthCheck {
    fn drop(&mut self) {
        if let Some(accepting) = self.accepting.take() {
            accepting.abort();
        }
    }
}

/// Accept connections and close them, until the task is cancelled.
///
/// An accept error ends the loop rather than spinning on it: the errors
/// that reach here are the ones that will keep happening — the listener
/// closed, the file-descriptor limit reached — and a tight loop over them
/// would burn a core.
async fn accept_loop(listener: TcpListener) {
    loop {
        match listener.accept().await {
            Ok((stream, _peer)) => {
                // Dropping the stream closes it. Nothing is written and
                // nothing is read: a probe that never writes must not be
                // kept waiting for a reply that is not coming.
                drop(stream);
            }
            Err(error) => {
                log_stopped_accepting(&error);
                return;
            }
        }
    }
}

// The log sites, in one place so that `--no-default-features` costs a few
// empty functions rather than `cfg` noise through the logic above.

#[cfg(feature = "tracing")]
fn log_listening(address: SocketAddr) {
    tracing::info!(%address, "health check listening");
}
#[cfg(not(feature = "tracing"))]
fn log_listening(_address: SocketAddr) {}

#[cfg(feature = "tracing")]
fn log_stopped(address: SocketAddr) {
    tracing::debug!(%address, "health check stopped");
}
#[cfg(not(feature = "tracing"))]
fn log_stopped(_address: SocketAddr) {}

#[cfg(feature = "tracing")]
fn log_ended_badly(error: &tokio::task::JoinError) {
    tracing::warn!(%error, "the health check accept task ended badly");
}
#[cfg(not(feature = "tracing"))]
fn log_ended_badly(_error: &tokio::task::JoinError) {}

#[cfg(feature = "tracing")]
fn log_did_not_stop(timeout: Duration) {
    tracing::warn!("the health check accept task did not stop within {timeout:?}");
}
#[cfg(not(feature = "tracing"))]
fn log_did_not_stop(_timeout: Duration) {}

#[cfg(feature = "tracing")]
fn log_stopped_accepting(error: &io::Error) {
    tracing::warn!(%error, "the health check listener stopped accepting");
}
#[cfg(not(feature = "tracing"))]
fn log_stopped_accepting(_error: &io::Error) {}

#[cfg(test)]
mod tests {
    use std::net::{Ipv4Addr, SocketAddr};

    use tokio::io::AsyncReadExt;
    use tokio::net::TcpStream;

    use super::*;

    /// Start a listener on an operating-system-chosen port.
    async fn started() -> HealthCheck {
        HealthCheck::start("127.0.0.1", 0)
            .await
            .expect("binding to an ephemeral port")
    }

    #[tokio::test]
    async fn a_probe_connects() {
        let health = started().await;
        assert!(TcpStream::connect(health.local_address()).await.is_ok());
        health.stop().await;
    }

    #[tokio::test]
    async fn a_probe_sees_end_of_file_and_no_payload() {
        // The whole contract: connect, and be closed. A listener that wrote
        // a banner would make a probe wait for one.
        let health = started().await;
        let mut stream = TcpStream::connect(health.local_address()).await.unwrap();

        let mut buffer = Vec::new();
        let read = tokio::time::timeout(Duration::from_secs(2), stream.read_to_end(&mut buffer))
            .await
            .expect("the connection is closed promptly")
            .expect("reading to end of file");

        assert_eq!(read, 0, "the listener must write nothing");
        assert!(buffer.is_empty());
        health.stop().await;
    }

    #[tokio::test]
    async fn stopping_refuses_later_probes() {
        let health = started().await;
        let address = health.local_address();
        health.stop().await;

        assert!(TcpStream::connect(address).await.is_err());
    }

    #[tokio::test]
    async fn binding_a_taken_port_is_an_error_not_a_panic() {
        let held = started().await;
        let address = held.local_address();

        let error = HealthCheck::start(&address.ip().to_string(), address.port())
            .await
            .expect_err("the port is already bound");

        assert!(
            error.to_string().contains(&address.port().to_string()),
            "the message must name what it could not bind: {error}"
        );
        held.stop().await;
    }

    #[tokio::test]
    async fn a_port_can_be_rebound_after_stopping() {
        // What SO_REUSEADDR is for: a restart must not fail on TIME_WAIT.
        let first = started().await;
        let address = first.local_address();
        first.stop().await;

        let second = HealthCheck::start(&address.ip().to_string(), address.port()).await;
        assert!(second.is_ok(), "{:?}", second.err());
        second.unwrap().stop().await;
    }

    #[tokio::test]
    async fn defaults_apply_when_nothing_is_configured() {
        // Absent means the default, not off.
        let health = HealthCheck::start_or_default(None, Some(0)).await.unwrap();
        assert_eq!(health.local_address().ip().to_string(), DEFAULT_HOST);
        health.stop().await;
    }

    #[tokio::test]
    async fn a_resolved_address_can_be_bound_directly() {
        let health = HealthCheck::start_at(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .await
            .unwrap();
        assert!(TcpStream::connect(health.local_address()).await.is_ok());
        health.stop().await;
    }

    #[tokio::test]
    async fn several_probes_are_served() {
        // Platforms probe repeatedly; one connection must not end the loop.
        let health = started().await;
        for _ in 0..5 {
            assert!(TcpStream::connect(health.local_address()).await.is_ok());
        }
        health.stop().await;
    }

    #[tokio::test]
    async fn dropping_without_stopping_releases_the_port() {
        // A service cannot forget to stop it.
        let address = {
            let health = started().await;
            health.local_address()
        };

        // The accept task is aborted on drop; give the runtime a moment to
        // run the cancellation before asserting the socket has gone.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(TcpStream::connect(address).await.is_err());
    }

    #[tokio::test]
    async fn a_shutdown_timeout_can_be_chosen() {
        let health = started().await;
        let address = health.local_address();
        health.stop_within(Duration::from_millis(250)).await;
        assert!(TcpStream::connect(address).await.is_err());
    }
}
