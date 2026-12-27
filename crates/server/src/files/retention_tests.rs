use std::{
    fs,
    os::unix::{ffi::OsStringExt, fs::symlink},
    time::{Duration, SystemTime},
};

use super::super::catalog::unix_seconds;
use super::*;

fn fixture() -> (tempfile::TempDir, Store, Resource) {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    fs::write(data.path().join("files/note.txt"), "synthetic content").unwrap();
    let root = store.get("").unwrap();
    let item = store.list(&root.id, 100, "").unwrap().entries.remove(0);
    (data, store, item)
}

fn expiry(store: &Store, id: &str) -> i64 {
    store
        .catalog
        .connection()
        .query_row(
            "SELECT expires_at FROM trash_retention WHERE entry_id=?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

fn set_expiry(store: &Store, id: &str, deadline: i64) {
    store
        .catalog
        .connection()
        .execute(
            "UPDATE trash_retention SET expires_at=?2 WHERE entry_id=?1",
            rusqlite::params![id, deadline],
        )
        .unwrap();
}

fn finish_cleanup(store: &Store) {
    for _ in 0..100 {
        let Some(job) = store.next_purge_job().unwrap() else {
            return;
        };
        if job.step().unwrap() {
            store.finish_purge_job(&job).unwrap();
        }
    }
    panic!("synthetic cleanup did not finish in its bounded steps");
}

#[test]
fn confirmed_purge_requires_visible_current_trash_and_survives_restart() {
    let (data, store, file) = fixture();
    assert!(store.delete_trash_entry(&file.id, &file.revision).is_err());
    store
        .set_entries_hidden(std::slice::from_ref(&file.id), true)
        .unwrap();
    let item = store.trash(&file.id, &file.revision).unwrap();
    assert!(
        store
            .with_vault_access(false, |s| s.delete_trash_entry(&item.id, &item.revision))
            .is_err()
    );
    assert!(store.delete_trash_entry(&item.id, "stale").is_err());
    assert!(expiry(&store, &item.id) > unix_seconds());
    store.delete_trash_entry(&item.id, &item.revision).unwrap();
    assert_eq!(store.list_trash(10, "").unwrap().total, 0);
    assert!(store.restore(&item.id, &item.revision, &[]).is_err());
    drop(store);
    let reopened = Store::open(data.path()).unwrap();
    assert!(reopened.next_purge_job().unwrap().is_some());
    finish_cleanup(&reopened);
    assert_eq!(
        fs::read_dir(data.path().join("state/staging"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn rubbish_bin_retention_starts_at_trash_time_and_enforces_exact_deadline() {
    let (data, store, item) = fixture();
    File::open(data.path().join("files/note.txt"))
        .unwrap()
        .set_times(
            fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1)),
        )
        .unwrap();
    let item = store.get(&item.id).unwrap();
    let now = super::super::catalog::unix_seconds();
    let trashed = store.trash(&item.id, &item.revision).unwrap();
    let deadline = expiry(&store, &item.id);
    assert!(
        (now + 30 * 24 * 60 * 60..=super::super::catalog::unix_seconds() + 30 * 24 * 60 * 60)
            .contains(&deadline)
    );
    assert!(data.path().join("state/trash").join(&item.id).exists());

    // An erroneously future-dated maintenance request cannot retire an item
    // before its persisted deadline passes according to the real clock.
    store.prepare_expired_trash(deadline).unwrap();
    assert!(store.next_purge_job().unwrap().is_none());
    assert_eq!(store.get(&trashed.id).unwrap().name, "note.txt");

    // Fixed past times make the exact boundary deterministic without sleeping.
    set_expiry(&store, &item.id, 100);
    store.prepare_expired_trash(99).unwrap();
    assert!(store.next_purge_job().unwrap().is_none());
    store.prepare_expired_trash(100).unwrap();
    assert!(matches!(store.get(&item.id), Err(Error::NotFound)));
    assert!(store.next_purge_job().unwrap().is_some());
    finish_cleanup(&store);
    assert!(!data.path().join("state/trash").join(&item.id).exists());
    assert!(store.next_purge_job().unwrap().is_none());
    assert!(
        store
            .changes(0, 100)
            .unwrap()
            .iter()
            .any(|change| change.entry_id == item.id && change.kind == Action::Removed as i32)
    );
}

#[test]
fn restoring_an_item_cancels_retention_and_never_deletes_the_live_file() {
    let (data, store, item) = fixture();
    let trashed = store.trash(&item.id, &item.revision).unwrap();
    let restored = store.restore(&trashed.id, &trashed.revision, &[]).unwrap();
    assert_eq!(restored.id, item.id);
    assert_eq!(
        store
            .catalog
            .connection()
            .query_row("SELECT count(*) FROM trash_retention", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    store.prepare_expired_trash(i64::MAX).unwrap();
    finish_cleanup(&store);
    assert_eq!(
        fs::read_to_string(data.path().join("files/note.txt")).unwrap(),
        "synthetic content"
    );
}

#[test]
fn expired_nested_cleanup_resumes_after_restart_and_does_not_follow_links() {
    let data = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("sentinel"), "outside must remain").unwrap();
    let store = Store::open(data.path()).unwrap();
    let folder_path = data.path().join("files/folder");
    fs::create_dir_all(folder_path.join("nested")).unwrap();
    for index in 0..300 {
        fs::write(
            folder_path.join("nested").join(format!("{index}.txt")),
            "fixture",
        )
        .unwrap();
    }
    symlink(outside.path(), folder_path.join("directory-link")).unwrap();
    symlink(
        outside.path().join("sentinel"),
        folder_path.join("file-link"),
    )
    .unwrap();
    fs::write(
        folder_path.join(std::ffi::OsString::from_vec(b"nonutf8-\xff".to_vec())),
        "fixture",
    )
    .unwrap();
    let root = store.get("").unwrap();
    let folder = store.list(&root.id, 100, "").unwrap().entries.remove(0);
    let trashed = store.trash(&folder.id, &folder.revision).unwrap();
    set_expiry(&store, &trashed.id, 0);
    store
        .prepare_expired_trash(super::super::catalog::unix_seconds())
        .unwrap();
    let job = store.next_purge_job().unwrap().unwrap();
    assert!(!job.step().unwrap());
    drop(job);
    drop(store);

    let store = Store::open(data.path()).unwrap();
    assert!(store.next_purge_job().unwrap().is_some());
    finish_cleanup(&store);
    assert_eq!(
        fs::read_to_string(outside.path().join("sentinel")).unwrap(),
        "outside must remain"
    );
    assert!(store.list_trash(100, "").unwrap().entries.is_empty());
    assert!(
        fs::read_dir(data.path().join("state/staging"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn crash_after_expired_trash_rename_recovers_before_physical_cleanup() {
    let (data, store, item) = fixture();
    let trashed = store.trash(&item.id, &item.revision).unwrap();
    set_expiry(&store, &trashed.id, 0);
    let intent = Intent {
        id: trashed.id.clone(),
        from: trashed.location,
        to: Location::new(Area::Stage, "purge-synthetic-recovery"),
        identity: Identity::new(&trashed.entry),
        action: Action::Removed,
        origin: None,
        upload_id: None,
        preserve_hidden: false,
        preserve_processing: (false, false),
    };
    assert!(
        store
            .catalog
            .begin_purge(&intent, super::super::catalog::unix_seconds())
            .unwrap()
    );
    store
        .trash
        .rename(&intent.from.path, &store.stage, &intent.to.path)
        .unwrap();
    drop(store);
    let store = Store::open(data.path()).unwrap();
    assert!(matches!(store.get(&item.id), Err(Error::NotFound)));
    assert!(store.next_purge_job().unwrap().is_some());
    finish_cleanup(&store);
    assert!(store.next_purge_job().unwrap().is_none());
}

#[test]
fn blocked_expiry_preparation_retries_only_the_failed_item_across_restarts() {
    for metadata_failure in [false, true] {
        let (data, store, blocked) = fixture();
        let outside = tempfile::tempdir().unwrap();
        let sentinel = outside.path().join("sentinel");
        fs::write(&sentinel, "outside synthetic content").unwrap();
        store.trash(&blocked.id, &blocked.revision).unwrap();
        fs::write(
            data.path().join("files/healthy.txt"),
            "healthy synthetic content",
        )
        .unwrap();
        let root = store.get("").unwrap();
        let healthy = store.list(&root.id, 100, "").unwrap().entries.remove(0);
        store.trash(&healthy.id, &healthy.revision).unwrap();
        set_expiry(&store, &blocked.id, 1);
        set_expiry(&store, &healthy.id, 2);

        let blocked_path = data.path().join("state/trash").join(&blocked.id);
        if metadata_failure {
            fs::remove_file(&blocked_path).unwrap();
            symlink(&sentinel, &blocked_path).unwrap();
        } else {
            // Replace the inode while both files exist, avoiding inode reuse.
            let replacement = data.path().join("state/replacement");
            fs::write(&replacement, "replacement synthetic content").unwrap();
            fs::rename(replacement, &blocked_path).unwrap();
        }
        let now = unix_seconds();
        store.prepare_expired_trash(now).unwrap();
        assert!(matches!(store.get(&healthy.id), Err(Error::NotFound)));
        assert!(store.catalog.by_id(&blocked.id).unwrap().is_some());
        assert!(store.catalog.expired_trash(now + 59, 8).unwrap().is_empty());
        assert_eq!(
            store.catalog.expired_trash(now + 60, 8).unwrap()[0].id,
            blocked.id
        );
        finish_cleanup(&store);
        drop(store);

        let store = Store::open(data.path()).unwrap();
        assert_eq!(expiry(&store, &blocked.id), 1);
        assert!(store.catalog.expired_trash(now + 59, 8).unwrap().is_empty());
        assert_eq!(
            store.catalog.expired_trash(now + 60, 8).unwrap()[0].id,
            blocked.id
        );
        assert!(store.next_purge_job().unwrap().is_none());
        assert_eq!(
            fs::read_to_string(&sentinel).unwrap(),
            "outside synthetic content"
        );
    }
}

#[test]
fn expiry_preparation_propagates_catalog_failures_without_deferring_items() {
    let (data, store, item) = fixture();
    store.trash(&item.id, &item.revision).unwrap();
    set_expiry(&store, &item.id, 0);
    store
        .catalog
        .connection()
        .execute_batch(
            "CREATE TEMP TRIGGER fail_purge_intent BEFORE INSERT ON pending
             BEGIN SELECT RAISE(ABORT, 'synthetic catalog failure'); END;",
        )
        .unwrap();
    assert!(matches!(
        store.prepare_expired_trash(unix_seconds()),
        Err(Error::Catalog(_))
    ));
    assert!(data.path().join("state/trash").join(&item.id).exists());
    assert_eq!(
        store.catalog.expired_trash(unix_seconds(), 8).unwrap()[0].id,
        item.id
    );
    assert!(store.catalog.pending().unwrap().is_none());
}

#[test]
fn purge_rollback_recovers_crashes_before_and_after_the_return_rename() {
    for already_renamed in [false, true] {
        let (data, store, item) = fixture();
        let trashed = store.trash(&item.id, &item.revision).unwrap();
        let deadline = expiry(&store, &trashed.id);
        let intent = Intent {
            id: trashed.id.clone(),
            from: trashed.location,
            to: Location::new(Area::Stage, "purge-synthetic-rollback"),
            identity: Identity::new(&trashed.entry),
            action: Action::Removed,
            origin: None,
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        };
        assert!(store.catalog.begin_purge(&intent, deadline).unwrap());
        store
            .trash
            .rename(&intent.from.path, &store.stage, &intent.to.path)
            .unwrap();
        store.catalog.begin_purge_rollback().unwrap();
        if already_renamed {
            store
                .stage
                .rename(&intent.to.path, &store.trash, &intent.from.path)
                .unwrap();
        }
        // Once rollback begins, later expiry must not change its direction.
        set_expiry(&store, &item.id, 0);
        drop(store);

        let store = Store::open(data.path()).unwrap();
        assert!(store.catalog.pending().unwrap().is_none());
        assert!(store.next_purge_job().unwrap().is_none());
        assert_eq!(expiry(&store, &item.id), 0);
        let returned = store.get(&item.id).unwrap();
        store
            .restore(&returned.id, &returned.revision, &[])
            .unwrap();
        assert_eq!(
            fs::read_to_string(data.path().join("files/note.txt")).unwrap(),
            "synthetic content"
        );
    }
}

#[tokio::test]
async fn blocked_physical_cleanup_does_not_starve_healthy_jobs_and_persists_retry() {
    let (data, store, healthy) = fixture();
    let mut deepest = data.path().join("files/deep");
    for _ in 0..257 {
        deepest.push("nested");
    }
    fs::create_dir_all(&deepest).unwrap();
    fs::write(deepest.join("sentinel"), "deep synthetic content").unwrap();
    let root = store.get("").unwrap();
    let blocked = store
        .list(&root.id, 100, "")
        .unwrap()
        .entries
        .into_iter()
        .find(|entry| entry.name == "deep")
        .unwrap();
    let blocked = store.trash(&blocked.id, &blocked.revision).unwrap();
    let healthy = store.trash(&healthy.id, &healthy.revision).unwrap();
    for (resource, name) in [
        (&blocked, "purge-000-blocked"),
        (&healthy, "purge-zzz-healthy"),
    ] {
        set_expiry(&store, &resource.id, 0);
        let intent = Intent {
            id: resource.id.clone(),
            from: resource.location.clone(),
            to: Location::new(Area::Stage, name),
            identity: Identity::new(&resource.entry),
            action: Action::Removed,
            origin: None,
            upload_id: None,
            preserve_hidden: false,
            preserve_processing: (false, false),
        };
        assert!(store.catalog.begin_purge(&intent, unix_seconds()).unwrap());
        store
            .trash
            .rename(&intent.from.path, &store.stage, &intent.to.path)
            .unwrap();
        store.recover().unwrap();
    }
    assert_eq!(
        store.next_purge_job().unwrap().unwrap().name,
        "purge-000-blocked"
    );
    let shared = Arc::new(tokio::sync::Mutex::new(store));
    let observer = super::super::observer::Observer::start(
        data.path().join("files"),
        shared.clone(),
        None,
        super::super::progress::IndexingProgress::new(),
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let done = {
                let store = shared.lock().await;
                !store.catalog.has_purge_job("purge-zzz-healthy").unwrap()
                    && store.next_purge_job().unwrap().is_none()
            };
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("blocked cleanup must leave healthy jobs available");
    drop(observer);
    let store = Arc::try_unwrap(shared).ok().unwrap().into_inner();
    assert!(store.catalog.has_purge_job("purge-000-blocked").unwrap());
    assert!(!data.path().join("state/staging/purge-zzz-healthy").exists());
    drop(store);

    let store = Store::open(data.path()).unwrap();
    assert!(store.next_purge_job().unwrap().is_none());
    assert_eq!(
        store.catalog.purge_jobs(i64::MAX, 8).unwrap()[0].0,
        "purge-000-blocked"
    );
    assert!(data.path().join("state/staging/purge-000-blocked").exists());
}

#[tokio::test]
async fn background_observer_purges_expired_items_without_a_browser_request() {
    let (data, store, item) = fixture();
    store.trash(&item.id, &item.revision).unwrap();
    set_expiry(&store, &item.id, 0);
    let shared = Arc::new(tokio::sync::Mutex::new(store));
    let observer = super::super::observer::Observer::start(
        data.path().join("files"),
        shared.clone(),
        None,
        super::super::progress::IndexingProgress::new(),
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let done = {
                let store = shared.lock().await;
                store.catalog.purge_jobs(i64::MAX, 1).unwrap().is_empty()
                    && matches!(store.get(&item.id), Err(Error::NotFound))
            };
            if done {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("expired item should be purged by background maintenance");
    drop(observer);
    assert!(!data.path().join("state/trash").join(&item.id).exists());
}
