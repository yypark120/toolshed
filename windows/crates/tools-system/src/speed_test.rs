//! Network Speed Test. Windows has no `networkQuality`, so this measures against Cloudflare's
//! public speed endpoints over HTTPS: idle latency, download and upload on several connections at
//! once, and latency while the line is busy (reported as round trips per minute, like Apple's
//! responsiveness figure).

use crate::util::arg_u64;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use toolshed_kit::{bail, json, Ctx, CustomUi, Result, Ui, Value};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub const SERVER: &str = "https://speed.cloudflare.com";
const STREAMS: usize = 6;
const DOWN_CHUNK: u64 = 25_000_000;
const UP_CHUNK: u64 = 8_000_000;

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Measurement {
    pub down_mbps: f64,
    pub up_mbps: f64,
    pub latency_ms: f64,
    pub jitter_ms: f64,
    /// Latency measured while downloading and uploading.
    pub loaded_latency_ms: f64,
    /// Round trips per minute under load.
    pub rpm: f64,
    pub bytes_down: u64,
    pub bytes_up: u64,
    /// The Cloudflare data center that answered ("ATL"), if it said.
    pub server: String,
}

fn agent() -> ureq::Agent {
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_recv_response(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(60)))
        .max_idle_connections_per_host(STREAMS * 2)
        .user_agent("Toolshed")
        .build();
    ureq::Agent::new_with_config(config)
}

/// One round trip with an empty body, and the server's own handling time taken out.
fn ping(agent: &ureq::Agent, base: &str, server: &mut String) -> Result<f64> {
    let start = Instant::now();
    let mut response = agent.get(format!("{base}/__down?bytes=0")).call().map_err(friendly)?;
    let _ = response.body_mut().read_to_vec();
    let total = start.elapsed().as_secs_f64() * 1000.0;
    let headers = response.headers();
    if server.is_empty() {
        if let Some(colo) = headers.get("colo").and_then(|v| v.to_str().ok()) {
            *server = colo.to_string();
        }
    }
    let inside = headers
        .get("server-timing")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split("cfRequestDuration;dur=").nth(1))
        .and_then(|v| v.split([',', ';']).next()?.trim().parse::<f64>().ok())
        .unwrap_or(0.0);
    Ok(if inside < total { total - inside } else { total })
}

fn friendly(error: ureq::Error) -> toolshed_kit::ToolError {
    match error {
        ureq::Error::StatusCode(429) => toolshed_kit::err!("The speed test server says to wait a minute before testing again."),
        ureq::Error::StatusCode(code) => toolshed_kit::err!("The speed test server answered with error {code}."),
        other => toolshed_kit::err!("Couldn't reach the speed test server. Check the internet connection. ({other})"),
    }
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

/// The request body: a counted stream of filler that stops early once the phase is over.
struct Upload<'a> {
    left: u64,
    sent: &'a AtomicU64,
    stop: &'a AtomicBool,
}

impl Read for Upload<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("stopped"));
        }
        let n = (buf.len() as u64).min(self.left).min(64 * 1024) as usize;
        buf[..n].fill(b'0');
        self.left -= n as u64;
        self.sent.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

struct Phase {
    mbps: f64,
    bytes: u64,
    latencies: Vec<f64>,
}

/// Runs one direction for `length`, reporting speed a few times a second. The first fifth is
/// warm-up (connections still ramping) and doesn't count.
#[allow(clippy::too_many_arguments)]
fn phase(ctx: &Ctx, agent: &ureq::Agent, base: &str, name: &str, upload: bool, length: Duration, from: f64, to: f64) -> Result<Phase> {
    let bytes = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let failure: Mutex<Option<toolshed_kit::ToolError>> = Mutex::new(None);
    let latencies = Mutex::new(Vec::new());
    let mut mbps = 0.0;

    std::thread::scope(|scope| {
        for _ in 0..STREAMS {
            scope.spawn(|| {
                let mut buffer = vec![0u8; 128 * 1024];
                let mut failures = 0;
                while !stop.load(Ordering::Relaxed) {
                    let result: std::result::Result<(), ureq::Error> = (|| {
                        if upload {
                            let mut body = Upload { left: UP_CHUNK, sent: &bytes, stop: &stop };
                            let mut response = agent
                                .post(format!("{base}/__up"))
                                .header("content-length", UP_CHUNK.to_string())
                                .header("content-type", "application/octet-stream")
                                .send(ureq::SendBody::from_reader(&mut body))?;
                            let _ = response.body_mut().read_to_vec();
                        } else {
                            let response = agent.get(format!("{base}/__down?bytes={DOWN_CHUNK}")).call()?;
                            let mut reader = response.into_body().into_reader();
                            while !stop.load(Ordering::Relaxed) {
                                let n = reader.read(&mut buffer)?;
                                if n == 0 {
                                    break;
                                }
                                bytes.fetch_add(n as u64, Ordering::Relaxed);
                            }
                        }
                        Ok(())
                    })();
                    match result {
                        Err(e) if !stop.load(Ordering::Relaxed) => {
                            failures += 1;
                            if failures >= 3 {
                                *failure.lock().unwrap_or_else(|p| p.into_inner()) = Some(friendly(e));
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(200));
                        }
                        _ => {}
                    }
                }
            });
        }
        // Latency while the line is busy.
        scope.spawn(|| {
            let mut server = String::new();
            std::thread::sleep(length / 5);
            while !stop.load(Ordering::Relaxed) {
                if let Ok(ms) = ping(agent, base, &mut server) {
                    latencies.lock().unwrap_or_else(|p| p.into_inner()).push(ms);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
        });

        let start = Instant::now();
        let warmup = length / 5;
        let mut baseline: Option<(Instant, u64)> = None;
        let mut last = (start, 0u64);
        while start.elapsed() < length && !ctx.is_cancelled() {
            std::thread::sleep(Duration::from_millis(100));
            let now = Instant::now();
            let total = bytes.load(Ordering::Relaxed);
            if baseline.is_none() && now - start >= warmup {
                baseline = Some((now, total));
            }
            if now - last.0 >= Duration::from_millis(250) {
                let current = (total - last.1) as f64 * 8.0 / (now - last.0).as_secs_f64() / 1e6;
                last = (now, total);
                if let Some((since, at)) = baseline.filter(|(since, _)| now > *since) {
                    mbps = (total - at) as f64 * 8.0 / (now - since).as_secs_f64() / 1e6;
                }
                let done = (start.elapsed().as_secs_f64() / length.as_secs_f64()).min(1.0);
                ctx.progress(from + (to - from) * done);
                ctx.emit("progress", json!({ "phase": name, "current_mbps": current, "mbps": if baseline.is_some() { mbps } else { current } }));
            }
            // Every stream gave up: no point waiting out the clock.
            if total == 0 && failure.lock().unwrap_or_else(|p| p.into_inner()).is_some() && start.elapsed() > Duration::from_secs(2) {
                break;
            }
        }
        if let Some((since, at)) = baseline {
            let elapsed = since.elapsed().as_secs_f64();
            if elapsed > 0.0 {
                mbps = (bytes.load(Ordering::Relaxed) - at) as f64 * 8.0 / elapsed / 1e6;
            }
        }
        stop.store(true, Ordering::Relaxed);
    });

    ctx.check()?;
    let total = bytes.load(Ordering::Relaxed);
    let failed = failure.into_inner().unwrap_or_else(|p| p.into_inner());
    if mbps <= 0.0 {
        if let Some(error) = failed {
            return Err(error);
        }
        bail!("The test didn't return results.");
    }
    Ok(Phase { mbps, bytes: total, latencies: latencies.into_inner().unwrap_or_else(|p| p.into_inner()) })
}

/// The whole test against a server with the `__down` / `__up` endpoints.
pub fn run(ctx: &Ctx, base: &str, seconds: u64) -> Result<Measurement> {
    let agent = agent();
    let length = Duration::from_secs(seconds.clamp(1, 30));
    let mut out = Measurement::default();

    // The first request pays for DNS, TCP and TLS; it isn't a latency sample.
    ping(&agent, base, &mut out.server)?;
    let mut idle = Vec::new();
    for i in 0..12 {
        ctx.check()?;
        idle.push(ping(&agent, base, &mut out.server)?);
        ctx.progress(0.08 * (i + 1) as f64 / 12.0);
        ctx.emit("progress", json!({ "phase": "latency", "latency_ms": median(&idle) }));
    }
    out.latency_ms = median(&idle);
    out.jitter_ms = idle.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (idle.len().max(2) - 1) as f64;

    let down = phase(ctx, &agent, base, "download", false, length, 0.08, 0.54)?;
    out.down_mbps = down.mbps;
    out.bytes_down = down.bytes;
    let up = phase(ctx, &agent, base, "upload", true, length, 0.54, 1.0)?;
    out.up_mbps = up.mbps;
    out.bytes_up = up.bytes;

    let mut loaded = down.latencies;
    loaded.extend(up.latencies);
    out.loaded_latency_ms = if loaded.is_empty() { out.latency_ms } else { median(&loaded) };
    out.rpm = if out.loaded_latency_ms > 0.0 { 60_000.0 / out.loaded_latency_ms } else { 0.0 };
    ctx.progress(1.0);
    Ok(out)
}

pub(crate) fn ui() -> Ui {
    CustomUi::new("speed-test").ui()
}

pub(crate) fn call(ctx: &Ctx, action: &str, args: &Value) -> Result<Value> {
    match action {
        // { seconds? } → the result; "progress" events while it runs.
        "run" => {
            let seconds = arg_u64(args, "seconds").unwrap_or(8);
            Ok(serde_json::to_value(run(ctx, SERVER, seconds)?)?)
        }
        _ => bail!("Network Speed Test has no action called {action}."),
    }
}
