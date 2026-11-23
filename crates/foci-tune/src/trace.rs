//! Trace interface readers: one blocking task per board, frames broadcast by serial.

use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use bytes::Bytes;
use foci_trace_usb::{OpenTraceDevice, find_trace_devices};
use tokio::sync::broadcast;
use tracing::warn;

use crate::live::LiveState;

const TRANSFER_SIZE: usize = 4096;
const READ_TIMEOUT: Duration = Duration::from_millis(100);
const WARN_INTERVAL: Duration = Duration::from_secs(60);

// Re-export shared items from foci-trace-usb for public use
pub use foci_trace_usb::session::{FrameSource, PumpEnd, candidate_serials, serials_to_open};

/// Reads `source` until it fails or `stop` is set, updating `live` and broadcasting each
/// assembled frame as `(serial, frame)`.
///
/// Garbage bytes never end the loop: the assembler resyncs, and a header it cannot
/// parse drops its buffer. The board is marked open on entry and closed on exit.
pub fn pump_source(
    source: &mut dyn FrameSource,
    live: &Mutex<LiveState>,
    tx: &broadcast::Sender<(String, Bytes)>,
    stop: &AtomicBool,
) -> PumpEnd {
    let serial = source.serial().to_owned();
    lock(live).mark_open(&serial, Instant::now());

    let mut sink = |serial: &str, frame: Bytes| {
        let now = Instant::now();
        let mut state = lock(live);
        state.ingest(serial, &frame, now);
        let _ = tx.send((serial.to_owned(), frame));
    };

    let outcome = foci_trace_usb::session::pump_source(source, &mut sink, stop);
    lock(live).mark_closed(&serial);
    outcome.end
}

fn lock(live: &Mutex<LiveState>) -> std::sync::MutexGuard<'_, LiveState> {
    live.lock().unwrap_or_else(PoisonError::into_inner)
}

struct UsbSource {
    serial: String,
    reader: Box<dyn Read + Send>,
    _device: OpenTraceDevice,
}

impl FrameSource for UsbSource {
    fn serial(&self) -> &str {
        &self.serial
    }

    fn read_chunk(&mut self, buf: &mut [u8]) -> io::Result<Option<usize>> {
        match self.reader.read(buf) {
            Ok(n) => Ok(Some(n)),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Discovers FOCI trace interfaces and keeps one reader task per board running until
/// `stop` is set, retrying lost interfaces with backoff.
pub async fn run_trace_reader(
    live: Arc<Mutex<LiveState>>,
    tx: broadcast::Sender<(String, Bytes)>,
    stop: Arc<AtomicBool>,
) {
    let active: Arc<Mutex<HashSet<String>>> = Arc::default();
    let mut backoff = foci_trace_usb::session::Backoff::new();
    let mut last_warned: HashMap<String, Instant> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        let active_now = active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let scan = tokio::task::spawn_blocking(move || {
            let wanted = serials_to_open(
                &candidate_serials().map_err(|e| e.to_string())?,
                &active_now,
            );
            let mut opened = Vec::new();
            let mut failed = Vec::new();
            for serial in wanted {
                match find_trace_devices(std::slice::from_ref(&serial)) {
                    Ok(devices) => opened.extend(devices),
                    Err(e) => failed.push((serial, e.to_string())),
                }
            }
            Ok::<_, String>((opened, failed))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        let found = match scan {
            Ok((devices, failed)) => {
                let now = Instant::now();
                for (serial, error) in failed {
                    let due = last_warned
                        .get(&serial)
                        .is_none_or(|at| now.duration_since(*at) >= WARN_INTERVAL);
                    if due {
                        warn!(%serial, %error, "cannot open trace interface");
                        last_warned.insert(serial, now);
                    }
                }
                let found = !devices.is_empty();
                for device in devices {
                    last_warned.remove(&device.info.serial);
                    spawn_reader(device, &live, &tx, &stop, &active);
                }
                found
            }
            Err(e) => {
                warn!(error = %e, "trace interface scan failed");
                false
            }
        };
        tokio::time::sleep(backoff.next(found)).await;
    }
}

fn spawn_reader(
    device: OpenTraceDevice,
    live: &Arc<Mutex<LiveState>>,
    tx: &broadcast::Sender<(String, Bytes)>,
    stop: &Arc<AtomicBool>,
    active: &Arc<Mutex<HashSet<String>>>,
) {
    let serial = device.info.serial.clone();
    if !active
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(serial.clone())
    {
        return;
    }
    let (live, tx, stop, active) = (live.clone(), tx.clone(), stop.clone(), active.clone());
    tokio::task::spawn_blocking(move || {
        match device.bulk_reader(TRANSFER_SIZE, READ_TIMEOUT) {
            Ok(reader) => {
                let mut source = UsbSource {
                    serial: serial.clone(),
                    reader: Box::new(reader),
                    _device: device,
                };
                if let PumpEnd::Lost(e) = pump_source(&mut source, &live, &tx, &stop) {
                    warn!(%serial, error = %e, "trace interface lost");
                }
            }
            Err(e) => warn!(%serial, error = %e, "cannot open trace endpoint"),
        }
        active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&serial);
    });
}
