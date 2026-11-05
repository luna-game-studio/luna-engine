use std::sync::mpsc;
use std::time::Duration;

#[test]
fn there_is_at_least_one_worker_thread() {
    assert!(luna_platform::thread_count() >= 1);
}

#[test]
fn spawned_tasks_run() {
    let (tx, rx) = mpsc::channel();
    for i in 0..4 {
        let tx = tx.clone();
        luna_platform::spawn_task(move || tx.send(i).unwrap());
    }
    let mut got: Vec<i32> = (0..4)
        .map(|_| rx.recv_timeout(Duration::from_secs(5)).unwrap())
        .collect();
    got.sort();
    assert_eq!(got, [0, 1, 2, 3]);
}
