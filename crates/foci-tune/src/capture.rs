//! Zstd-compressed capture files in the `foci-trace` format.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::JoinHandle;

use foci_trace_capture::{CaptureClock, ZstdWriter};
use foci_tune_analysis::protocol::{ControlState, Frame, decode_frame};

const QUEUE_DEPTH: usize = 8192;

/// What a finished capture holds.
#[derive(Debug, Clone)]
pub struct CaptureSummary {
    /// Where the capture was written.
    pub path: PathBuf,
    /// Firmware frames written.
    pub frames: u64,
    /// Uncompressed frame bytes written.
    pub frame_bytes: u64,
    /// Size of the compressed file.
    pub file_bytes: u64,
    /// First control state per channel (source index) pushed after a metadata frame.
    pub first_control_state: HashMap<u8, ControlState>,
}

/// A capture file being written: a zstd frame holding a `foci-trace` capture.
///
/// The zstd encoder is not `Send`, so a worker thread owns it and `push` hands frames
/// over a bounded queue; the `Capture` itself can move between tasks.
pub struct Capture {
    path: PathBuf,
    frames_tx: mpsc::SyncSender<Vec<u8>>,
    worker: JoinHandle<io::Result<()>>,
    frames: u64,
    frame_bytes: u64,
    seen_metadata: bool,
    first_control_state: HashMap<u8, ControlState>,
}

impl Capture {
    /// Creates `path` (which must not exist) and writes the file header and the device
    /// table record for `serial`.
    ///
    /// # Errors
    ///
    /// I/O errors from creating or writing the file, or from the system clock.
    pub fn start(path: &Path, serial: &str) -> io::Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        let (frames_tx, frames_rx) = mpsc::sync_channel(QUEUE_DEPTH);
        let (ready_tx, ready_rx) = mpsc::channel();
        let serial = serial.to_owned();
        let worker = std::thread::Builder::new()
            .name("capture-writer".into())
            .spawn(move || write_capture(file, &serial, &frames_rx, &ready_tx))?;
        ready_rx
            .recv()
            .map_err(|_| io::Error::other("capture writer exited during start"))??;
        Ok(Self {
            path: path.to_owned(),
            frames_tx,
            worker,
            frames: 0,
            frame_bytes: 0,
            seen_metadata: false,
            first_control_state: HashMap::new(),
        })
    }

    /// Appends one assembled frame. A write failure ends the writer and is reported by
    /// [`Capture::finish`].
    ///
    /// Blocks while the writer queue is full, so it must not be called from an async worker
    /// thread. The first control state per channel is recorded only for frames pushed after a
    /// metadata frame.
    pub fn push(&mut self, frame: &[u8]) {
        if self.frames_tx.send(frame.to_vec()).is_err() {
            return;
        }
        self.frames += 1;
        self.frame_bytes += frame.len() as u64;
        match decode_frame(frame) {
            Ok(Frame::Metadata(..)) => self.seen_metadata = true,
            Ok(Frame::ControlState(h, state)) if self.seen_metadata => {
                self.first_control_state
                    .entry(h.source_index)
                    .or_insert(state);
            }
            _ => {}
        }
    }

    /// Ends the zstd frame and closes the file. Consumes the capture, so nothing can be
    /// pushed afterwards.
    ///
    /// # Errors
    ///
    /// The first write error hit by the writer, or an error finalizing the file.
    pub fn finish(self) -> io::Result<CaptureSummary> {
        drop(self.frames_tx);
        self.worker
            .join()
            .map_err(|_| io::Error::other("capture writer panicked"))??;
        Ok(CaptureSummary {
            file_bytes: std::fs::metadata(&self.path)?.len(),
            path: self.path,
            frames: self.frames,
            frame_bytes: self.frame_bytes,
            first_control_state: self.first_control_state,
        })
    }
}

fn write_capture(
    file: File,
    serial: &str,
    frames_rx: &mpsc::Receiver<Vec<u8>>,
    ready_tx: &mpsc::Sender<io::Result<()>>,
) -> io::Result<()> {
    let clock = CaptureClock::new().map_err(io::Error::other)?;
    let mut writer = match ZstdWriter::new(BufWriter::new(file), &clock) {
        Ok(mut writer) => {
            writer.write_device_table(0, host_recv_ns(&clock)?, "", "", serial, b"")?;
            let _ = ready_tx.send(Ok(()));
            writer
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return Ok(());
        }
    };
    while let Ok(frame) = frames_rx.recv() {
        writer.write_firmware_frame(0, host_recv_ns(&clock)?, &frame)?;
    }
    writer.flush()?;
    let mut out = writer.finish()?;
    out.flush()
}

fn host_recv_ns(clock: &CaptureClock) -> io::Result<u64> {
    clock.host_recv_ns().map_err(io::Error::other)
}
