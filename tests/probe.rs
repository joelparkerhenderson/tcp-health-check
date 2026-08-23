//! The probe binary, against a real listener.
//!
//! The unit tests exercise the listener and the probe's argument handling
//! separately. This runs the actual compiled binary against an actual
//! socket, which is the only thing that proves the pair works — and the
//! only thing that would have caught, say, a probe that resolved the right
//! address and then connected to a different one.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;

use tcp_health_check::HealthCheck;

/// The binary cargo just built for this test.
const PROBE: &str = env!("CARGO_BIN_EXE_health-probe");

#[tokio::test]
async fn the_probe_succeeds_against_a_running_listener() {
    let health = HealthCheck::start("127.0.0.1", 0).await.unwrap();
    let port = health.local_address().port();

    let status = Command::new(PROBE)
        .arg(port.to_string())
        .status()
        .expect("running the probe");

    assert!(status.success(), "exit status was {status}");
    health.stop().await;
}

#[tokio::test]
async fn the_probe_fails_once_the_listener_has_stopped() {
    let health = HealthCheck::start("127.0.0.1", 0).await.unwrap();
    let port = health.local_address().port();
    health.stop().await;

    let output = Command::new(PROBE)
        .arg(port.to_string())
        .output()
        .expect("running the probe");

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("not accepting connections"),
        "the reason must reach stderr, so a health log carries it"
    );
}

#[tokio::test]
async fn the_probe_reads_the_environment_when_given_no_argument() {
    let health = HealthCheck::start("127.0.0.1", 0).await.unwrap();
    let port = health.local_address().port();

    let status = Command::new(PROBE)
        .env("HEALTH_CHECK_HOST", "127.0.0.1")
        .env("HEALTH_CHECK_PORT", port.to_string())
        .status()
        .expect("running the probe");

    assert!(status.success());
    health.stop().await;
}

#[tokio::test]
async fn an_argument_beats_the_environment() {
    let health = HealthCheck::start("127.0.0.1", 0).await.unwrap();
    let port = health.local_address().port();

    let status = Command::new(PROBE)
        .arg(port.to_string())
        // A port nothing is on: if this won, the probe would fail.
        .env("HEALTH_CHECK_PORT", "1")
        .status()
        .expect("running the probe");

    assert!(status.success());
    health.stop().await;
}

#[tokio::test]
async fn a_whole_address_is_accepted_as_the_argument() {
    let health = HealthCheck::start("127.0.0.1", 0).await.unwrap();
    let address = health.local_address();

    let status = Command::new(PROBE)
        .arg(address.to_string())
        .status()
        .expect("running the probe");

    assert!(status.success());
    health.stop().await;
}

#[tokio::test]
async fn a_blank_variable_is_absent_rather_than_a_failure() {
    // A templated container definition whose source was empty produces
    // exactly this, and it must fall back to the default rather than
    // failing to parse.
    let health = HealthCheck::start("127.0.0.1", 0).await.unwrap();
    let port = health.local_address().port();

    let status = Command::new(PROBE)
        .arg(port.to_string())
        .env("HEALTH_CHECK_HOST", "  ")
        .env("HEALTH_CHECK_TIMEOUT_MS", "")
        .status()
        .expect("running the probe");

    assert!(status.success());
    health.stop().await;
}
