# tcp-health-check

A TCP liveness listener that accepts a connection and closes it — plus a
static probe binary for images that have no shell.

```rust
use tcp_health_check::HealthCheck;

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let health = HealthCheck::start("0.0.0.0", 9000).await?;
// ... run the service ...
health.stop().await;
# Ok(())
# }
```

Most container platforms probe a process by opening a TCP connection: a
successful connect means the process is alive and its runtime is scheduling
work. That is the whole contract. This listener accepts a connection and
immediately closes it, writing nothing and reading nothing.

An HTTP probe would be more informative, and would also mean every background
worker in an estate carried an HTTP stack for the sake of one endpoint. For a
queue consumer with no other server in it, this is the only answer that does
not add a dependency tree to answer a question with one bit in it.

## The probe binary is the other half

A platform that probes from outside the container needs nothing in the image.
**Docker Compose and Podman Compose do**: `healthcheck` runs a command
*inside* the container, and a distroless or scratch image has no shell, no
`curl`, no `nc`, and no Python to write the four-line socket script with.

`health-probe` is one static binary, built by the toolchain you already have,
depending on nothing but `std`:

```dockerfile
COPY --from=builder /target/release/health-probe /health-probe
HEALTHCHECK --interval=10s --timeout=3s CMD ["/health-probe"]
```

```text
health-probe                  # HEALTH_CHECK_HOST/PORT, or 127.0.0.1:9000
health-probe 9000             # a port
health-probe 10.0.0.4:9000    # a whole address
```

| Variable | Default |
| --- | --- |
| `HEALTH_CHECK_HOST` | `127.0.0.1` |
| `HEALTH_CHECK_PORT` | `9000` |
| `HEALTH_CHECK_TIMEOUT_MS` | `1500` |

An argument beats a variable, and a blank variable counts as absent — a
templated definition whose source was empty produces `HEALTH_CHECK_PORT=`
routinely. It connects to loopback by default, because the probe runs *inside*
the container even when the listener binds `0.0.0.0`. Exit 0 means healthy;
the reason for a failure goes to stderr, so `docker inspect`'s health log
carries it rather than an empty failure.

## Details that turned out to matter

**Binding is reported, not swallowed.** A container that cannot bind its
health check will be killed by the platform, and it should say why first.
`BindError` names the address it could not bind.

**A restart does not fail on `TIME_WAIT`**, because tokio's listener sets
`SO_REUSEADDR`. There is a test that stops a listener and rebinds the same
port.

**An accept error ends the loop rather than spinning on it.** The errors that
reach there are the ones that will keep happening — the listener closed, the
file-descriptor limit reached — and a tight loop over them would burn a core.

**Dropping stops it too.** `stop()` waits (briefly, since a platform is
usually already counting down to `SIGKILL`); dropping aborts. A service cannot
forget to release the port.

**Absent means the default, not off.** `start_or_default(None, None)` binds
`127.0.0.1:9000`. "Not configured" and "switched off" are different
intentions, and only one of them should be expressible by leaving a variable
out.

## Features

- `tracing` *(default)* — a few log lines about the socket. Optional because
  a library should not conscript a caller into a log facade.

## License

MIT or Apache-2.0, at your option.
