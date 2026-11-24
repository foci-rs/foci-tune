//! Adapter over foci-trace-proto for protocol 25 trace frames.
//!
//! This module wraps the shared foci-trace-proto decoder and enforces the protocol-25-only
//! restriction that foci-tune requires. It provides a stable public API for the 13 call sites
//! in the foci-tune codebase.

use thiserror::Error;

/// Trace protocol version this decoder accepts.
pub const PROTOCOL_VERSION: u8 = 25;
/// Most sources a metadata frame may declare.
const MAX_SOURCES: u8 = 16;
/// Length of the fixed frame header in bytes.
pub const FRAME_HEADER_LEN: usize = foci_trace_proto::FRAME_HEADER_LEN;
/// Header flag: frames were dropped immediately before this one.
pub const FLAG_DROP_GAP_BEFORE_THIS_FRAME: u8 = 1;

/// Frame types this decoder understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameType {
    /// High-rate critical sample.
    Critical = 1,
    /// Stream metadata.
    Metadata = 5,
    /// Applied control-state snapshot.
    ControlState = 10,
}

/// Fixed frame header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameHeader {
    /// Protocol version byte.
    pub protocol_version: u8,
    /// Raw frame type byte.
    pub frame_type: u8,
    /// Frame flags; see [`FLAG_DROP_GAP_BEFORE_THIS_FRAME`].
    pub flags: u8,
    /// Payload length in bytes.
    pub payload_len: u16,
    /// Source kind byte.
    pub source_kind: u8,
    /// Source index within its kind.
    pub source_index: u8,
    /// Per-source frame sequence number.
    pub sequence: u32,
    /// MCU timestamp in clock ticks.
    pub timestamp_ticks: u64,
    /// Boot identifier of the emitting MCU session.
    pub boot_id: u32,
}

impl From<foci_trace_proto::FrameHeader> for FrameHeader {
    fn from(h: foci_trace_proto::FrameHeader) -> Self {
        Self {
            protocol_version: h.protocol_version,
            frame_type: h.frame_type,
            flags: h.flags,
            payload_len: h.payload_len,
            source_kind: h.source_kind,
            source_index: h.source_index,
            sequence: h.sequence,
            timestamp_ticks: h.timestamp_ticks,
            boot_id: h.boot_id,
        }
    }
}

/// Critical sample payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Critical {
    /// Commanded step position.
    pub step_position: i32,
    /// TMC4671 actual position.
    pub tmc_position_actual: i32,
    /// Position error.
    pub position_error: i32,
    /// Target velocity.
    pub target_velocity: i32,
    /// TMC4671 actual velocity.
    pub pid_velocity_actual: i32,
    /// Cached velocity feedforward offset.
    pub cached_pid_velocity_offset: i32,
    /// Velocity error.
    pub velocity_error: i32,
    /// Sample flag bits.
    pub sample_flags: u8,
    /// Torque target at the torque controller input, the high half of
    /// `PID_TORQUE_TARGET_TORQUE_ACTUAL`.
    pub torque_target: i16,
    /// Measured torque current, the low half of `PID_TORQUE_TARGET_TORQUE_ACTUAL`.
    pub torque_actual: i16,
}

impl From<foci_trace_proto::Critical> for Critical {
    fn from(c: foci_trace_proto::Critical) -> Self {
        // For protocol version 25, extract torque from interim_pid_torque_target_actual
        let torque_packed = c.interim_pid_torque_target_actual.unwrap_or(0);
        let torque_target = (torque_packed >> 16) as u16 as i16;
        let torque_actual = torque_packed as u16 as i16;

        Self {
            step_position: c.step_position,
            tmc_position_actual: c.tmc_position_actual,
            position_error: c.position_error,
            target_velocity: c.target_velocity,
            pid_velocity_actual: c.pid_velocity_actual,
            cached_pid_velocity_offset: c.cached_pid_velocity_offset,
            velocity_error: c.velocity_error,
            sample_flags: c.sample_flags,
            torque_target,
            torque_actual,
        }
    }
}

/// Applied control-state payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlState {
    /// Change sequence counter.
    pub change_sequence: u32,
    /// Tick at which the change was applied.
    pub applied_tick: u64,
    /// Applied request code.
    pub applied_request: u8,
    /// Encoder counts per revolution.
    pub encoder_counts_per_rev: u32,
    /// PWM frequency in Hz.
    pub pwm_hz: u32,
    /// Velocity meter selector.
    pub velocity_meter: u8,
    /// Velocity filter corner in Hz.
    pub velocity_filter_hz: u16,
    /// Torque filter corner in Hz.
    pub torque_filter_hz: u16,
    /// Position filter corner in Hz.
    pub position_filter_hz: u16,
    /// Flux filter corner in Hz.
    pub flux_filter_hz: u16,
    /// Velocity loop P gain.
    pub velocity_p: i32,
    /// Velocity loop I gain.
    pub velocity_i: i32,
    /// Position loop P gain.
    pub position_p: i32,
    /// Position loop I gain.
    pub position_i: i32,
    /// Torque loop P gain.
    pub torque_p: i32,
    /// Torque loop I gain.
    pub torque_i: i32,
    /// Flux loop P gain.
    pub flux_p: i32,
    /// Flux loop I gain.
    pub flux_i: i32,
    /// Velocity feedforward enabled.
    pub velocity_ff_enable: bool,
    /// Velocity feedforward in permille.
    pub velocity_ff_permille: u16,
    /// Acceleration feedforward enabled.
    pub accel_ff_enable: bool,
    /// Acceleration feedforward gain.
    pub accel_ff_gain: u16,
    /// Deceleration feedforward gain.
    pub decel_ff_gain: u16,
    /// Run current setting.
    pub run_current: u32,
    /// Voltage limit setting.
    pub voltage_limit: u16,
}

impl From<foci_trace_proto::ControlState> for ControlState {
    fn from(c: foci_trace_proto::ControlState) -> Self {
        Self {
            change_sequence: c.change_sequence,
            applied_tick: c.applied_tick,
            applied_request: c.applied_request,
            encoder_counts_per_rev: c.encoder_counts_per_rev,
            pwm_hz: c.pwm_frequency_hz,
            velocity_meter: c.velocity_meter,
            velocity_filter_hz: c.velocity_filter_hz,
            torque_filter_hz: c.torque_filter_hz,
            position_filter_hz: c.position_filter_hz,
            flux_filter_hz: c.flux_filter_hz,
            velocity_p: c.velocity_p,
            velocity_i: c.velocity_i,
            position_p: c.position_p,
            position_i: c.position_i,
            torque_p: c.torque_p,
            torque_i: c.torque_i,
            flux_p: c.flux_p,
            flux_i: c.flux_i,
            velocity_ff_enable: c.velocity_ff_enable,
            velocity_ff_permille: c.velocity_ff_permille,
            accel_ff_enable: c.accel_ff_enable,
            accel_ff_gain: c.accel_ff_gain,
            decel_ff_gain: c.decel_ff_gain,
            run_current: c.run_current,
            voltage_limit: c.voltage_limit,
        }
    }
}

/// Stream metadata payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    /// MCU clock frequency in Hz.
    pub clock_freq: u32,
    /// Critical sample rate in Hz (0 when dormant).
    pub critical_hz: u32,
    /// Control-detail rate in Hz.
    pub control_detail_hz: u32,
    /// Status rate in Hz.
    pub status_hz: u32,
    /// Firmware identifier string.
    pub firmware_id: String,
    /// Product string.
    pub product: String,
    /// Serial string.
    pub serial: String,
    /// Declared sources as (kind, index, label).
    pub sources: Vec<(u8, u8, String)>,
}

impl TryFrom<foci_trace_proto::Metadata> for Metadata {
    type Error = DecodeError;

    fn try_from(m: foci_trace_proto::Metadata) -> Result<Self, Self::Error> {
        match m {
            foci_trace_proto::Metadata::Supported(s) => Ok(Self {
                clock_freq: s.clock_freq,
                critical_hz: s.critical_hz,
                control_detail_hz: s.control_detail_hz,
                status_hz: s.status_hz,
                firmware_id: s.firmware_id,
                product: s.product,
                serial: s.serial,
                sources: s
                    .sources
                    .into_iter()
                    .map(|src| (src.source_kind, src.source_index, src.label))
                    .collect(),
            }),
            foci_trace_proto::Metadata::Unsupported { .. } => {
                Err(DecodeError::Payload("unsupported metadata schema version"))
            }
        }
    }
}

/// A decoded frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Frame {
    /// Critical sample.
    Critical(FrameHeader, Critical),
    /// Control-state snapshot.
    ControlState(FrameHeader, ControlState),
    /// Stream metadata.
    Metadata(FrameHeader, Metadata),
    /// Any other frame type; payload is not decoded.
    Other(FrameHeader),
}

/// Reasons a frame fails to decode.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecodeError {
    /// Fewer bytes than the header or declared payload requires.
    #[error("frame truncated")]
    Truncated,
    /// Magic number mismatch.
    #[error("bad frame magic")]
    BadMagic,
    /// Protocol version other than [`PROTOCOL_VERSION`].
    #[error("unsupported protocol version {0}")]
    UnsupportedVersion(u8),
    /// Structurally invalid payload.
    #[error("invalid payload: {0}")]
    Payload(&'static str),
}

/// Decode one frame from the start of `bytes`.
///
/// Trailing bytes beyond the declared payload are ignored.
///
/// # Errors
///
/// Returns [`DecodeError`] when the header is malformed, the protocol version
/// is not 25, or the payload is short or structurally invalid.
pub fn decode_frame(bytes: &[u8]) -> Result<Frame, DecodeError> {
    // Parse the header first to check the protocol version before attempting payload decode
    if bytes.len() < FRAME_HEADER_LEN {
        return Err(DecodeError::Truncated);
    }

    let header = foci_trace_proto::FrameHeader::parse(bytes).map_err(|e| match e {
        foci_trace_proto::ProtocolError::BadMagic => DecodeError::BadMagic,
        foci_trace_proto::ProtocolError::TruncatedHeader => DecodeError::Truncated,
        foci_trace_proto::ProtocolError::UnsupportedHeaderLength(_) => {
            DecodeError::Payload("unsupported header length")
        }
        foci_trace_proto::ProtocolError::PayloadLengthTooLarge(_, _, _) => {
            DecodeError::Payload("payload length exceeds maximum")
        }
    })?;

    // Enforce protocol version 25
    if header.protocol_version != PROTOCOL_VERSION {
        return Err(DecodeError::UnsupportedVersion(header.protocol_version));
    }

    // Check if this is a frame type we decode (Critical=1, Metadata=5, ControlState=10)
    // For other frame types, return Frame::Other without attempting payload decode
    match header.frame_type {
        1 | 5 | 10 => {
            // Decode the full frame for typed frames only
            let frame = foci_trace_proto::decode_frame(bytes).map_err(|e| match e {
                foci_trace_proto::DecodeError::Truncated(_) => DecodeError::Truncated,
                foci_trace_proto::DecodeError::Header(h) => match h {
                    foci_trace_proto::ProtocolError::BadMagic => DecodeError::BadMagic,
                    foci_trace_proto::ProtocolError::TruncatedHeader => DecodeError::Truncated,
                    foci_trace_proto::ProtocolError::UnsupportedHeaderLength(_) => {
                        DecodeError::Payload("unsupported header length")
                    }
                    foci_trace_proto::ProtocolError::PayloadLengthTooLarge(_, _, _) => {
                        DecodeError::Payload("payload length exceeds maximum")
                    }
                },
                foci_trace_proto::DecodeError::PayloadTooShort { .. } => DecodeError::Truncated,
            })?;

            // Convert to foci-tune's frame representation
            let header_converted = frame.header.into();
            Ok(match frame.body {
                foci_trace_proto::FrameBody::Critical(c) => {
                    Frame::Critical(header_converted, c.into())
                }
                foci_trace_proto::FrameBody::ControlState(c) => {
                    Frame::ControlState(header_converted, c.into())
                }
                foci_trace_proto::FrameBody::Metadata(m) => {
                    // Check source count before converting (only Supported variant has sources)
                    if let foci_trace_proto::Metadata::Supported(ref s) = m
                        && s.sources.len() > usize::from(MAX_SOURCES)
                    {
                        return Err(DecodeError::Payload("metadata source count exceeds 16"));
                    }
                    Frame::Metadata(header_converted, m.try_into()?)
                }
                _ => Frame::Other(header_converted),
            })
        }
        _ => {
            // Unknown frame types are not decoded, but a short payload is still truncation.
            if bytes.len() < FRAME_HEADER_LEN + usize::from(header.payload_len) {
                return Err(DecodeError::Truncated);
            }
            Ok(Frame::Other(header.into()))
        }
    }
}
