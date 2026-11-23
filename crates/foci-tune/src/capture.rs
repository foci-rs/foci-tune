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

enum CaptureMessage {
    Frame(Vec<u8>),
    Finish { lost: u64 },
}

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
    frames_tx: mpsc::SyncSender<CaptureMessage>,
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
        if self
            .frames_tx
            .send(CaptureMessage::Frame(frame.to_vec()))
            .is_err()
        {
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
    /// # Arguments
    ///
    /// * `lost` - Number of frames lost due to channel overflow. If > 0, a host-loss
    ///   record is written before finishing the zstd frame.
    ///
    /// # Errors
    ///
    /// The first write error hit by the writer, or an error finalizing the file.
    pub fn finish(self, lost: u64) -> io::Result<CaptureSummary> {
        // Send the finish message with the lost count
        let _ = self.frames_tx.send(CaptureMessage::Finish { lost });
        drop(self.frames_tx);
        // The worker will write the host-loss record if lost > 0 before finishing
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
    frames_rx: &mpsc::Receiver<CaptureMessage>,
    ready_tx: &mpsc::Sender<io::Result<()>>,
) -> io::Result<()> {
    let clock = CaptureClock::new().map_err(io::Error::other)?;
    let start_host_ns = host_recv_ns(&clock)?;
    let mut writer = match ZstdWriter::new(BufWriter::new(file), &clock) {
        Ok(mut writer) => {
            writer.write_device_table(0, start_host_ns, "", "", serial, b"")?;
            let _ = ready_tx.send(Ok(()));
            writer
        }
        Err(e) => {
            let _ = ready_tx.send(Err(e));
            return Ok(());
        }
    };
    let mut lost = 0u64;
    while let Ok(msg) = frames_rx.recv() {
        match msg {
            CaptureMessage::Frame(frame) => {
                writer.write_firmware_frame(0, host_recv_ns(&clock)?, &frame)?;
            }
            CaptureMessage::Finish { lost: l } => {
                lost = l;
                break;
            }
        }
    }
    // Write host-loss record if any frames were lost
    if lost > 0 {
        use foci_trace_capture::HostLoss;
        writer.write_host_loss(
            0,
            start_host_ns,
            host_recv_ns(&clock)?,
            HostLoss {
                channel_drops: lost,
                resync_bytes: 0,
                usb_errors: 0,
            },
        )?;
    }
    writer.flush()?;
    let mut out = writer.finish()?;
    out.flush()
}

fn host_recv_ns(clock: &CaptureClock) -> io::Result<u64> {
    clock.host_recv_ns().map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use foci_trace_capture::CaptureReader;

    #[test]
    fn test_finish_with_lost_frames_writes_host_loss_record() {
        let temp_dir = tempfile::tempdir().unwrap();
        let path = temp_dir.path().join("test.ftrf");

        let mut capture = Capture::start(&path, "TEST_SERIAL").unwrap();

        // Push a few frames
        let frame = vec![0xAA; 32];
        for _ in 0..10 {
            capture.push(&frame);
        }

        // Finish with lost=5
        let summary = capture.finish(5).unwrap();
        assert_eq!(summary.frames, 10);

        // Read back the capture (decompress zstd first)
        let compressed = std::fs::read(&path).unwrap();
        let decompressed = zstd::decode_all(&compressed[..]).unwrap();
        let mut reader = CaptureReader::new(&decompressed[..]).unwrap();

        let mut device_records = 0;
        let mut firmware_records = 0;
        let mut host_loss_records = Vec::new();

        for record in reader.records() {
            let record = record.unwrap();
            match record.record_type {
                1 => device_records += 1,   // RECORD_TYPE_DEVICE_TABLE
                2 => firmware_records += 1, // RECORD_TYPE_FIRMWARE_FRAME
                3 => {
                    // RECORD_TYPE_HOST_LOSS
                    // Parse the payload: interval_start (8), channel_drops (8), resync_bytes (8), usb_errors (8)
                    assert_eq!(record.payload.len(), 32);
                    let channel_drops =
                        u64::from_le_bytes(record.payload[8..16].try_into().unwrap());
                    let resync_bytes =
                        u64::from_le_bytes(record.payload[16..24].try_into().unwrap());
                    let usb_errors = u64::from_le_bytes(record.payload[24..32].try_into().unwrap());
                    host_loss_records.push((channel_drops, resync_bytes, usb_errors));
                }
                _ => panic!("unexpected record type {}", record.record_type),
            }
        }

        assert_eq!(device_records, 1);
        assert_eq!(firmware_records, 10);
        assert_eq!(host_loss_records.len(), 1);
        assert_eq!(host_loss_records[0], (5, 0, 0)); // channel_drops=5, others=0
    }

    #[test]
    fn test_finish_with_no_lost_frames_writes_no_host_loss_record() {
        let temp_dir = tempfile::tempdir().unwrap();
        let path = temp_dir.path().join("test.ftrf");

        let mut capture = Capture::start(&path, "TEST_SERIAL").unwrap();

        // Push a few frames
        let frame = vec![0xAA; 32];
        for _ in 0..10 {
            capture.push(&frame);
        }

        // Finish with lost=0
        let summary = capture.finish(0).unwrap();
        assert_eq!(summary.frames, 10);

        // Read back the capture (decompress zstd first)
        let compressed = std::fs::read(&path).unwrap();
        let decompressed = zstd::decode_all(&compressed[..]).unwrap();
        let mut reader = CaptureReader::new(&decompressed[..]).unwrap();

        let mut device_records = 0;
        let mut firmware_records = 0;
        let mut host_loss_records = 0;

        for record in reader.records() {
            let record = record.unwrap();
            match record.record_type {
                1 => device_records += 1,
                2 => firmware_records += 1,
                3 => host_loss_records += 1,
                _ => panic!("unexpected record type {}", record.record_type),
            }
        }

        assert_eq!(device_records, 1);
        assert_eq!(firmware_records, 10);
        assert_eq!(host_loss_records, 0);
    }
}
