use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxus_lib::interfaces::RawReading;
use fluxus_lib::models::{NetworkTick, TotalUsage};
use fluxus_lib::sampler;
use fluxus_lib::storage::{StorageWriter, UsageStorage};

#[tokio::test]
async fn sampler_runs_multiple_ticks_and_persists_deltas_on_shutdown() {
    static TICK_INDEX: AtomicUsize = AtomicUsize::new(0);
    TICK_INDEX.store(0, Ordering::SeqCst);

    fn fake_reader() -> anyhow::Result<Vec<RawReading>> {
        let idx = TICK_INDEX.fetch_add(1, Ordering::SeqCst) as u64;
        Ok(vec![
            RawReading {
                name: "lo".to_string(),
                rx_bytes: 50_000 * (idx + 1),
                tx_bytes: 50_000 * (idx + 1),
                is_up: true,
            },
            RawReading {
                name: "eth0".to_string(),
                rx_bytes: 1_000 + 2_000 * idx,
                tx_bytes: 500 + 1_000 * idx,
                is_up: true,
            },
        ])
    }

    let db = Arc::new(UsageStorage::open_in_memory().expect("open in-memory storage"));
    let writer = Arc::new(StorageWriter::spawn(Arc::clone(&db)).expect("spawn storage writer"));

    let emitted = Arc::new(Mutex::new(Vec::<NetworkTick>::new()));
    let emitted_clone = Arc::clone(&emitted);

    let (handle, join) = sampler::spawn_with_reader(
        250,
        Some(Arc::clone(&writer)),
        fake_reader,
        move |tick| {
            emitted_clone
                .lock()
                .expect("lock emitted ticks")
                .push(tick.clone());
            Ok(())
        },
        |_, _| {},
    );

    // Wait for at least 4 ticks (baseline + 3 delta ticks)
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if emitted.lock().expect("lock emitted ticks").len() >= 4 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("sampler should emit at least 4 ticks");

    handle.shutdown();
    tokio::time::timeout(Duration::from_secs(1), join)
        .await
        .expect("sampler loop should stop on shutdown")
        .expect("sampler task should exit cleanly");

    // Ensure writer handle is flushed/dropped before querying
    drop(handle);
    drop(writer);

    let ticks = emitted.lock().expect("lock emitted ticks");
    assert!(ticks.len() >= 4);
    assert_eq!(ticks[0].total.rx_bytes_per_sec, 0.0);
    assert!(ticks[1].total.rx_bytes_per_sec > 0.0);
    assert!(ticks[1].total.tx_bytes_per_sec > 0.0);

    let delta_ticks = (ticks.len() as u64) - 1;
    let total = db.total_usage().expect("query persisted total_usage");
    assert_eq!(
        total,
        TotalUsage {
            rx_bytes: 2_000 * delta_ticks,
            tx_bytes: 1_000 * delta_ticks,
        }
    );
}
