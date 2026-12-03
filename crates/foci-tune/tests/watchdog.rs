mod fake_moonraker;
mod rig;

use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use foci_tune::engine::{Engine, EngineConfig};
use foci_tune::live::LiveState;
use foci_tune::store::Store;
use foci_tune::watchdog::{PositionTrip, PositionWatch, position_error_um, watch_frames};
use tempfile::TempDir;
use tokio::sync::broadcast;
use tokio::time::timeout;

const LIMIT: f64 = 2000.0;
const WAIT: Duration = Duration::from_millis(100);

fn watch() -> PositionWatch {
    PositionWatch::new(LIMIT)
}

fn critical(channel: u8, error_units: i32) -> Bytes {
    let mut payload = rig::critical_payload(0, 0, 0);
    payload[8..12].copy_from_slice(&error_units.to_le_bytes());
    Bytes::from(rig::frame_bytes(25, 1, 0, (1, channel), 0, 0, &payload))
}

/// Units that convert to well over the limit at 40 mm rotation distance (about 3 mm).
const OVER: i32 = 5000;

#[test]
fn a_sustained_excess_trips_on_the_fifth_frame() {
    let mut w = watch();
    for _ in 0..4 {
        assert_eq!(w.push(2500.0), None);
    }
    assert_eq!(
        w.push(2500.0),
        Some(PositionTrip {
            error_um: 2500.0,
            limit_um: 2000.0,
            frames: 5
        })
    );
}

#[test]
fn either_sign_trips_and_reports_the_peak() {
    let mut w = watch();
    let mut trip = None;
    for e in [-2100.0, -2500.0, -2200.0, -2100.0, -2300.0] {
        trip = w.push(e);
    }
    assert_eq!(trip.map(|t| t.error_um), Some(2500.0));
}

#[test]
fn a_single_frame_glitch_does_not_trip() {
    let mut w = watch();
    for e in [2500.0; 4].into_iter().chain([0.0]).chain([2500.0; 4]) {
        assert_eq!(w.push(e), None);
    }
}

#[test]
fn an_error_exactly_at_the_limit_does_not_trip() {
    let mut w = watch();
    for _ in 0..10 {
        assert_eq!(w.push(2000.0), None);
    }
}

#[test]
fn a_gap_restarts_the_count() {
    let mut w = watch();
    for _ in 0..4 {
        assert_eq!(w.push(2500.0), None);
    }
    w.gap();
    for _ in 0..4 {
        assert_eq!(w.push(2500.0), None);
    }
    assert!(w.push(2500.0).is_some());
}

#[test]
fn a_watch_trips_only_once() {
    let mut w = watch();
    for _ in 0..4 {
        w.push(2500.0);
    }
    assert!(w.push(2500.0).is_some());
    for _ in 0..10 {
        assert_eq!(w.push(2500.0), None);
    }
}

#[test]
fn the_stored_healthy_maximum_does_not_trip() {
    let mut w = watch();
    for _ in 0..1000 {
        assert_eq!(w.push(621.0), None);
    }
}

#[test]
fn position_units_convert_to_micrometres() {
    assert_eq!(position_error_um(65536, 40.0), 40_000.0);
}

#[tokio::test]
async fn watch_frames_trips_on_five_critical_frames_of_its_channel() {
    let (tx, rx) = broadcast::channel(64);
    for _ in 0..5 {
        tx.send(("A".to_string(), critical(0, OVER))).unwrap();
    }
    let trip = timeout(WAIT, watch_frames(rx, "A", 0, 40.0, LIMIT, |_| {})).await;
    let trip = trip.expect("trips");
    assert_eq!(trip.frames, 5);
    assert_eq!(trip.limit_um, LIMIT);
}

#[tokio::test]
async fn watch_frames_ignores_another_channel_and_another_serial() {
    let (tx, rx) = broadcast::channel(64);
    for _ in 0..20 {
        tx.send(("A".to_string(), critical(1, OVER))).unwrap();
        tx.send(("B".to_string(), critical(0, OVER))).unwrap();
    }
    let out = timeout(WAIT, watch_frames(rx, "A", 0, 40.0, LIMIT, |_| {})).await;
    assert!(out.is_err());
}

#[tokio::test]
async fn watch_frames_restarts_its_count_after_lag() {
    let (tx, rx) = broadcast::channel(4);
    let mut lagged = 0u64;
    let mut fut = Box::pin(watch_frames(rx, "A", 0, 40.0, LIMIT, |n| lagged += n));
    // Three over-limit frames are consumed, so the run is 3 when the lag arrives.
    for _ in 0..3 {
        tx.send(("A".to_string(), critical(0, OVER))).unwrap();
    }
    assert!(timeout(WAIT, &mut fut).await.is_err());
    // Ten frames into a capacity of four while unpolled: six are lost, four survive.
    // Without the restart the run would be 3 + 4 = 7 and trip here.
    for _ in 0..10 {
        tx.send(("A".to_string(), critical(0, OVER))).unwrap();
    }
    assert!(timeout(WAIT, &mut fut).await.is_err());
    tx.send(("A".to_string(), critical(0, OVER))).unwrap();
    let trip = timeout(WAIT, &mut fut)
        .await
        .expect("trips after the fifth frame");
    assert_eq!(trip.frames, 5);
    drop(fut);
    assert!(lagged > 0);
}

#[tokio::test]
async fn watch_frames_never_returns_when_the_sender_closes() {
    let (tx, rx) = broadcast::channel::<(String, Bytes)>(4);
    drop(tx);
    let out = timeout(WAIT, watch_frames(rx, "A", 0, 40.0, LIMIT, |_| {})).await;
    assert!(out.is_err());
}

#[test]
fn an_engine_limit_that_is_nan_zero_or_too_large_is_invalid() {
    let with = |v: f64| {
        EngineConfig {
            max_position_error_um: v,
            ..EngineConfig::default()
        }
        .validate()
    };
    for bad in [f64::NAN, 0.0, -1.0, 5000.1] {
        assert!(with(bad).is_err(), "{bad}");
    }
    for good in [1.0, 2000.0, 5000.0] {
        assert!(with(good).is_ok(), "{good}");
    }
}

#[tokio::test]
async fn engine_start_refuses_an_invalid_position_error_limit() {
    let rig = rig::rig().await;
    let start = |limit: f64| {
        let dir = TempDir::new().unwrap();
        let store = Store::open(dir.path().to_owned()).unwrap();
        let config = EngineConfig {
            max_position_error_um: limit,
            ..rig::fast_config()
        };
        let live = Arc::new(Mutex::new(LiveState::default()));
        let (frames, _) = broadcast::channel(4);
        Engine::start(rig.client.clone(), live, frames, store, config).map(|_engine| dir)
    };
    for bad in [f64::NAN, f64::INFINITY, 0.0, 5000.1] {
        let err = start(bad)
            .err()
            .unwrap_or_else(|| panic!("{bad} was accepted"));
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput, "{bad}");
    }
    assert!(start(5000.0).is_ok());
}
