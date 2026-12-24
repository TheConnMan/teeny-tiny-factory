use super::*;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn test_dir() -> std::path::PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("tf-store-{}-{nonce}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn writer_claim_released_on_process_death() {
    const CHILD: &str = "TF_TEST_STORE_WRITER";
    if std::env::var_os(CHILD).is_some() {
        let path = Path::new("factory.db");
        assert!(!path.exists());
        let _writer = Store::try_claim_writer(path).unwrap().unwrap();
        let store = Store::open(path).unwrap();
        store
            .create_run(1, "label:1", "running", 1, "", "")
            .unwrap()
            .unwrap();
        store
            .with(|c| c.execute_batch("BEGIN IMMEDIATE; DELETE FROM runs"))
            .unwrap();
        std::fs::write("ready", "").unwrap();
        // EOF also releases this child if the parent test fails.
        std::io::stdin().read_line(&mut String::new()).unwrap();
        return;
    }
    let dir = test_dir();
    let path = dir.join("factory.db");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "store::tests::writer_claim_released_on_process_death",
        ])
        .env(CHILD, "1")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !dir.join("ready").exists() {
        assert!(child.try_wait().unwrap().is_none(), "writer exited early");
        assert!(Instant::now() < deadline, "writer never took the lock");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(Store::try_claim_writer(&path).unwrap().is_none());
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    {
        let _writer = Store::try_claim_writer(&path).unwrap().unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.latest_run(1).unwrap().unwrap().state, "running");
        assert!(
            store
                .create_run(1, "label:1", "queued", 2, "", "")
                .unwrap()
                .is_none()
        );
    }
    assert!(Store::try_claim_writer(&path).unwrap().is_some());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn separate_connections_share_one_run_and_sequence() {
    let dir = test_dir();
    let path = dir.join("factory.db");
    let db = Store::open(&path).unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(4));
    let workers: Vec<_> = (0..4)
        .map(|i| {
            let conn = Store::open(&path).unwrap();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                let created = conn
                    .create_run(42, "label:1", "running", 1, "", "")
                    .unwrap();
                let run = conn.latest_run(42).unwrap().unwrap().id;
                let message = conn
                    .save_composer_message(42, "client:1", "alice", "hello", false, run, 2)
                    .unwrap();
                for _ in 0..8 {
                    conn.add_output(42, run, 3, "raw", &format!("writer {i}"))
                        .unwrap();
                }
                (created.is_some(), message.created)
            })
        })
        .collect();
    let results: Vec<_> = workers.into_iter().map(|t| t.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.0).count(), 1);
    assert_eq!(results.iter().filter(|r| r.1).count(), 1);
    assert_eq!(db.runs_for_ticket(42).unwrap().len(), 1);
    assert_eq!(db.stored_messages(42).unwrap().len(), 1);
    let lines = db.outputs_for_ticket(42, 0).unwrap();
    assert_eq!(lines.len(), 32);
    assert!(
        lines
            .iter()
            .enumerate()
            .all(|(i, line)| line.seq == i as u64 + 1 && line.run == 1)
    );
    drop(db);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failed_migration_rolls_back_instead_of_losing_message_deduplication() {
    let dir = test_dir();
    let path = dir.join("factory.db");
    let db = Store::open(&path).unwrap();
    db.with(|c| {
        c.execute_batch(
            "ALTER TABLE tickets DROP COLUMN started_by;
             DROP INDEX messages_client_id;
             INSERT INTO messages(ticket,run,at,who,text,client_id)
             VALUES (1,1,1,'person','one','duplicate'),(1,1,2,'person','two','duplicate');",
        )
    })
    .unwrap();
    drop(db);
    assert!(Store::open(&path).is_err());
    let db = Connection::open(&path).unwrap();
    let restored: i64 = db
        .query_row(
            "SELECT count(*) FROM pragma_table_info('tickets') WHERE name='started_by'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(restored, 0);
    db.execute(
        "UPDATE messages SET client_id='unique' WHERE text='two'",
        [],
    )
    .unwrap();
    drop(db);
    assert_eq!(
        Store::open(&path)
            .unwrap()
            .stored_messages(1)
            .unwrap()
            .len(),
        2
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn historical_ids_do_not_collide_with_new_jobs_after_a_wipe() {
    let db = Store::open_memory().unwrap();
    db.reserve_run_ids(75).unwrap();
    db.restore_run(&RunRow { id: 2, ticket: 101, trigger: "label:22".into(),
        state: "pr_open".into(), ..Default::default() }).unwrap();
    db.reserve_run_ids(20).unwrap();
    assert_eq!(db.create_run(102, "label:23", "queued", 1, "", "").unwrap(), Some(76));
    assert_eq!(db.latest_run(101).unwrap().unwrap().id, 2);
}
