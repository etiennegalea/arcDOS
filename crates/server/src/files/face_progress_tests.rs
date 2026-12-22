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
            detected: 2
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
            detected: 0
        }
    );
}

#[test]
fn counts_exclude_hidden_paused_unsupported_empty_oversize_and_trashed_files() {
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
            pending: 1,
            ..Default::default()
        }
    );
    // Indexing and face processing remain independent.
    let visible = entry(&store, "paused-backup");
    store
        .set_processing_options(&visible.id, &visible.revision, Some(true), None)
        .unwrap();
    assert_eq!(store.face_progress(MODEL, 1000).unwrap().pending, 1);
}
