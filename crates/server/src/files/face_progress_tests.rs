use super::super::ai_client::FaceEmbedding;
use super::super::progress::FaceCounts;
use super::*;

const MODEL: &str = "fixture:scan-v1:1000";

#[test]
fn photo_listing_exposes_animal_types_only_for_the_authorized_current_revision() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let path = data.path().join("files/animals.jpg");
    fs::write(&path, "synthetic photo").unwrap();
    let photo = entry(&store, "animals.jpg");
    store
        .save_face_scan(
            &job(&photo),
            MODEL,
            Some(&[1; 32]),
            FaceScan {
                faces: Vec::new(),
                animal_types: Some(vec!["cat".into(), "dog".into()]),
                ..Default::default()
            },
        )
        .unwrap();
    let listed = store.vector_files("", true, false).unwrap().0;
    assert_eq!(listed[0].animal_types, ["cat", "dog"]);
    assert!(
        store.vector_files("", false, false).unwrap().0[0]
            .animal_types
            .is_empty()
    );
    store
        .set_entries_hidden(std::slice::from_ref(&photo.id), true)
        .unwrap();
    store.with_vault_access(false, |store| {
        assert!(store.vector_files("", true, false).unwrap().0.is_empty());
    });
    store
        .set_entries_hidden(std::slice::from_ref(&photo.id), false)
        .unwrap();
    fs::write(&path, "different synthetic photo").unwrap();
    assert!(
        store.vector_files("", true, false).unwrap().0[0]
            .animal_types
            .is_empty()
    );
}

fn entry(store: &Store, path: &str) -> Resource {
    store
        .get_path("", &path.split('/').map(str::to_owned).collect::<Vec<_>>())
        .unwrap()
}

fn job(resource: &Resource) -> Job {
    Job {
        id: resource.id.clone(),
        path: resource.location.path.clone(),
        revision: resource.revision.clone(),
    }
}

fn face(left: f32) -> FaceEmbedding {
    let mut vector = vec![0.0; super::super::ai_client::FACE_DIMENSIONS];
    vector[0] = 1.0;
    FaceEmbedding {
        bounds: [left, 0.1, left + 0.2, 0.4],
        vector,
        ..Default::default()
    }
}

#[test]
fn counts_track_current_model_failures_retries_source_changes_and_restart() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let files = data.path().join("files");
    for name in ["people.jpg", "empty.jpg", "broken.pdf", "pending.mp4"] {
        fs::write(files.join(name), "synthetic").unwrap();
    }
    let people = entry(&store, "people.jpg");
    let empty = entry(&store, "empty.jpg");
    let broken = entry(&store, "broken.pdf");
    entry(&store, "pending.mp4");
    store
        .save_face_scan(
            &job(&people),
            MODEL,
            Some(&[1; 32]),
            vec![face(0.1), face(0.5)],
        )
        .unwrap();
    store
        .save_face_scan(&job(&empty), MODEL, Some(&[2; 32]), Vec::new())
        .unwrap();
    store.fail_face_scan(&job(&broken), MODEL).unwrap();
    let expected = FaceCounts {
        processed: 2,
        pending: 1,
        failed: 1,
        detected: 2,
        ..Default::default()
    };
    assert_eq!(store.face_progress(MODEL, 1000).unwrap(), expected);
    drop(store);
    let store = Store::open(data.path()).unwrap();
    assert_eq!(store.face_progress(MODEL, 1000).unwrap(), expected);
    assert_eq!(
        store.face_progress("new-model", 1000).unwrap(),
        FaceCounts {
            pending: 4,
            ..Default::default()
        }
    );
    // A successful retry with no faces is still a processed file.
    store
        .save_face_scan(&job(&broken), MODEL, Some(&[3; 32]), Vec::new())
        .unwrap();
    assert_eq!(
        store.face_progress(MODEL, 1000).unwrap(),
        FaceCounts {
            processed: 3,
            pending: 1,
            failed: 0,
            detected: 2,
            ..Default::default()
        }
    );
    fs::write(files.join("people.jpg"), "changed synthetic image").unwrap();
    store.observe_path("people.jpg").unwrap();
    store.fail_face_scan(&job(&people), MODEL).unwrap(); // stale failures cannot overwrite current work
    assert_eq!(
        store.face_progress(MODEL, 1000).unwrap(),
        FaceCounts {
            processed: 2,
            pending: 2,
            failed: 0,
            detected: 0,
            ..Default::default()
        }
    );
}

#[test]
fn queue_totals_and_details_agree_on_scan_exclusions() {
    use super::super::{faces::ScanStatus, progress::FaceSnapshot};

    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let files = data.path().join("files");
    for folder in ["hidden", "paused", "paused-backup"] {
        fs::create_dir(files.join(folder)).unwrap();
        fs::write(files.join(folder).join("photo.jpg"), "synthetic").unwrap();
        entry(&store, &format!("{folder}/photo.jpg"));
    }
    let hidden = entry(&store, "hidden");
    store.set_entries_hidden(&[hidden.id], true).unwrap();
    let paused = entry(&store, "paused");
    store
        .set_processing_options(&paused.id, &paused.revision, None, Some(true))
        .unwrap();
    for (name, bytes) in [
        ("limit.jpg", vec![1; 1000]),
        ("empty.jpg", Vec::new()),
        ("note.txt", vec![1]),
        ("drawing.svg", vec![1]),
        ("new.heic", vec![1]),
        ("trashed.jpg", vec![1]),
    ] {
        fs::write(files.join(name), bytes).unwrap();
        let file = entry(&store, name);
        if name == "trashed.jpg" {
            store.trash(&file.id, &file.revision).unwrap();
        }
    }
    assert_eq!(
        store.face_progress(MODEL, 1000).unwrap(),
        FaceCounts {
            pending: 3,
            oversized: 1,
            empty: 1,
            paused: 1,
            unsupported: 1,
            ..Default::default()
        }
    );
    store.with_vault_access(false, |store| {
        assert_eq!(store.face_progress(MODEL, 1000).unwrap().pending, 2);
    });
    let mut jobs = Vec::new();
    let mut after = String::new();
    while let Some(next) = store.next_face_job(&after, MODEL, 1000).unwrap() {
        after.clone_from(&next.id);
        jobs.push(next.path);
    }
    jobs.sort();
    assert_eq!(
        jobs,
        ["hidden/photo.jpg", "new.heic", "paused-backup/photo.jpg"]
    );
    let snapshot = FaceSnapshot {
        model: Some(MODEL.into()),
        max_file_bytes: 1000,
        ..Default::default()
    };
    for (path, status) in [
        ("new.heic", ScanStatus::Pending),
        ("hidden/photo.jpg", ScanStatus::Pending),
        ("paused/photo.jpg", ScanStatus::Paused),
        ("limit.jpg", ScanStatus::Oversized),
        ("empty.jpg", ScanStatus::Empty),
        ("drawing.svg", ScanStatus::Unsupported),
    ] {
        let file = entry(&store, path);
        assert_eq!(
            store
                .face_scan_status(&file.id, &file.revision, &snapshot)
                .unwrap(),
            status,
            "{path}"
        );
    }
    let file = entry(&store, "new.heic");
    store.fail_face_scan(&job(&file), MODEL).unwrap();
    assert_eq!(
        store
            .face_scan_status(&file.id, &file.revision, &snapshot)
            .unwrap(),
        ScanStatus::Failed
    );
    store
        .save_face_scan(&job(&file), MODEL, Some(&[1; 32]), Vec::new())
        .unwrap();
    assert_eq!(
        store
            .face_scan_status(&file.id, &file.revision, &snapshot)
            .unwrap(),
        ScanStatus::Processed
    );
    // Indexing and face processing remain independent.
    let visible = entry(&store, "paused-backup");
    store
        .set_processing_options(&visible.id, &visible.revision, Some(true), None)
        .unwrap();
    assert_eq!(store.face_progress(MODEL, 1000).unwrap().pending, 2);
}

#[test]
fn vaulted_faces_are_scanned_without_labeling_public_photos_from_private_groups() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    for name in ["vaulted.jpg", "also-vaulted.jpg", "public.jpg"] {
        fs::write(data.path().join("files").join(name), name).unwrap();
    }
    let vaulted = entry(&store, "vaulted.jpg");
    let other = entry(&store, "also-vaulted.jpg");
    store
        .set_entries_hidden(&[vaulted.id.clone(), other.id.clone()], true)
        .unwrap();
    store
        .save_face_scan(&job(&vaulted), MODEL, Some(&[1; 32]), vec![face(0.1)])
        .unwrap();
    store
        .save_face_scan(&job(&other), MODEL, Some(&[2; 32]), vec![face(0.1)])
        .unwrap();
    let private_faces = store
        .photo_faces(&vaulted.id, &vaulted.revision, true, false)
        .unwrap();
    let other_faces = store
        .photo_faces(&other.id, &other.revision, true, false)
        .unwrap();
    assert_eq!(private_faces.0[0].group_id, other_faces.0[0].group_id);

    let public = entry(&store, "public.jpg");
    store
        .save_face_scan(&job(&public), MODEL, Some(&[3; 32]), vec![face(0.1)])
        .unwrap();
    store.with_vault_access(false, |store| {
        assert!(matches!(
            store.photo_faces(&vaulted.id, &vaulted.revision, true, false),
            Err(Error::NotFound)
        ));
        let public_faces = store
            .photo_faces(&public.id, &public.revision, true, false)
            .unwrap();
        assert_ne!(private_faces.0[0].group_id, public_faces.0[0].group_id);
        assert_eq!(store.face_progress(MODEL, 1000).unwrap().processed, 1);
    });
    assert_eq!(store.face_progress(MODEL, 1000).unwrap().processed, 3);
}
