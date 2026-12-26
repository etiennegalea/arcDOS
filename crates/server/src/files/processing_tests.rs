use super::super::ai_client::FaceEmbedding;
use super::*;

fn lookup(store: &Store, path: &str) -> Resource {
    store
        .get_path("", &path.split('/').map(str::to_owned).collect::<Vec<_>>())
        .unwrap()
}

fn index_all(store: &Store) {
    let batch = store
        .index_jobs(100)
        .unwrap()
        .into_iter()
        .map(|job| {
            let document = Document::read(&store.files_root(), &job, None).unwrap();
            (job, document)
        })
        .collect();
    store.write_index_batch(batch).unwrap();
}

#[test]
fn folder_rules_keep_cached_search_and_resume_new_or_changed_files() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let files = data.path().join("files");
    fs::create_dir(files.join("quiet")).unwrap();
    fs::create_dir(files.join("quiet-backup")).unwrap();
    fs::write(files.join("quiet/note.txt"), "cachedorchard").unwrap();
    fs::write(files.join("quiet-backup/note.txt"), "neighborharbor").unwrap();
    let note = lookup(&store, "quiet/note.txt");
    let neighbor = lookup(&store, "quiet-backup/note.txt");
    let folder = lookup(&store, "quiet");
    index_all(&store);
    assert_eq!(
        store
            .search("cachedorchard", &SearchFilter::default(), 10)
            .unwrap()
            .0
            .len(),
        1
    );
    store
        .set_processing_options(&folder.id, &folder.revision, Some(true), None)
        .unwrap();
    let paused = store.get(&note.id).unwrap();
    assert!(paused.processing.indexing_disabled);
    assert!(paused.processing.indexing_disabled_by_parent);
    assert!(!paused.processing.face_matching_disabled);
    assert!(
        !store
            .get(&neighbor.id)
            .unwrap()
            .processing
            .indexing_disabled
    );
    assert_eq!(
        store
            .search("cachedorchard", &SearchFilter::default(), 10)
            .unwrap()
            .0
            .len(),
        1
    );
    assert!(matches!(
        store.set_processing_options(&note.id, &note.revision, Some(false), None),
        Err(Error::Conflict(_))
    ));

    fs::write(files.join("quiet/note.txt"), "freshorchardcontent").unwrap();
    store.observe_path("quiet/note.txt").unwrap();
    fs::write(files.join("quiet/new.jpg"), "synthetic photo").unwrap();
    let photo = lookup(&store, "quiet/new.jpg");
    assert!(store.index_jobs(100).unwrap().is_empty());
    assert!(
        store
            .search("freshorchardcontent", &SearchFilter::default(), 10)
            .unwrap()
            .0
            .is_empty()
    );
    let face_job = store
        .next_face_job("", "face-model", 1000)
        .unwrap()
        .unwrap();
    assert_eq!(
        face_job.id, photo.id,
        "face matching remains independent of content indexing"
    );
    assert!(store.current_face_job(&face_job).unwrap());
    let current = store.get(&folder.id).unwrap();
    store
        .set_processing_options(&folder.id, &current.revision, Some(false), None)
        .unwrap();
    index_all(&store);
    assert_eq!(
        store
            .search("freshorchardcontent", &SearchFilter::default(), 10)
            .unwrap()
            .0
            .len(),
        1
    );
    assert!(!store.get(&note.id).unwrap().processing.indexing_disabled);
}

#[test]
fn face_pause_keeps_detections_names_and_blocks_new_or_inflight_scans() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    fs::write(data.path().join("files/photo.jpg"), "synthetic image").unwrap();
    let photo = lookup(&store, "photo.jpg");
    let job = store.next_face_job("", "faces-v1", 1000).unwrap().unwrap();
    let mut vector = vec![0.0; super::super::ai_client::FACE_DIMENSIONS];
    vector[0] = 1.0;
    store
        .save_face_scan(
            &job,
            "faces-v1",
            Some(&[1; 32]),
            vec![FaceEmbedding {
                bounds: [0.1, 0.1, 0.4, 0.4],
                vector,
                ..Default::default()
            }],
        )
        .unwrap();
    let original = store
        .photo_faces(&photo.id, &photo.revision, false, false)
        .unwrap()
        .0
        .pop()
        .unwrap();
    store
        .correct_photo_face(
            &photo.id,
            &photo.revision,
            &original.id,
            Correction::Name("Maya".into(), String::new()),
        )
        .unwrap();
    store
        .set_processing_options(&photo.id, &photo.revision, None, Some(true))
        .unwrap();
    assert!(store.next_face_job("", "faces-v2", 1000).unwrap().is_none());
    assert!(!store.current_face_job(&job).unwrap());
    store
        .save_face_scan(&job, "faces-v2", Some(&[2; 32]), Vec::new())
        .unwrap();
    let (cached, _, scanned) = store
        .photo_faces(&photo.id, &photo.revision, false, false)
        .unwrap();
    assert!(scanned);
    assert_eq!(cached[0].id, original.id);
    assert_eq!(cached[0].name, "Maya");
    assert!(!store.get(&photo.id).unwrap().processing.indexing_disabled);
    assert!(!store.index_jobs(100).unwrap().is_empty());
    store
        .set_processing_options(&photo.id, &photo.revision, None, Some(false))
        .unwrap();
    assert!(store.next_face_job("", "faces-v2", 1000).unwrap().is_some());
}

#[test]
fn paused_index_jobs_cannot_publish_and_rules_survive_replacement_move_and_restart() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let files = data.path().join("files");
    fs::write(files.join("note.txt"), "inflightorchard").unwrap();
    let note = lookup(&store, "note.txt");
    let job = store.index_jobs(1).unwrap().pop().unwrap();
    let document = Document::read(&store.files_root(), &job, None).unwrap();
    store
        .set_processing_options(&note.id, &note.revision, Some(true), Some(true))
        .unwrap();
    store.write_index_batch(vec![(job, document)]).unwrap();
    assert!(
        store
            .search("inflightorchard", &SearchFilter::default(), 10)
            .unwrap()
            .0
            .is_empty()
    );
    fs::write(files.join("replacement"), "replacement content").unwrap();
    fs::rename(files.join("replacement"), files.join("note.txt")).unwrap();
    let replaced = lookup(&store, "note.txt");
    assert!(replaced.processing.indexing_disabled && replaced.processing.face_matching_disabled);
    let root = store.get("").unwrap();
    let moved = store
        .move_entry(
            &replaced.id,
            &replaced.revision,
            &root.id,
            "renamed.txt",
            &root.revision,
            &[],
        )
        .unwrap();
    assert!(moved.processing.indexing_disabled && moved.processing.face_matching_disabled);
    drop(store);
    let store = Store::open(data.path()).unwrap();
    let restored = lookup(&store, "renamed.txt");
    assert!(restored.processing.indexing_disabled && restored.processing.face_matching_disabled);
    assert!(store.index_jobs(100).unwrap().is_empty());
}

#[test]
fn saving_text_preserves_explicit_rules_without_copying_inherited_rules() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    fs::create_dir(data.path().join("files/folder")).unwrap();
    fs::write(data.path().join("files/folder/note.txt"), "original").unwrap();
    let note = lookup(&store, "folder/note.txt");
    let folder = lookup(&store, "folder");
    store
        .set_processing_options(&note.id, &note.revision, Some(true), None)
        .unwrap();
    store
        .set_processing_options(&folder.id, &folder.revision, None, Some(true))
        .unwrap();
    let saved = store
        .save_text(&note.id, &note.revision, "updated")
        .unwrap();
    assert!(saved.processing.indexing_disabled);
    assert!(saved.processing.face_matching_disabled_by_parent);
    let current = store.get(&folder.id).unwrap();
    store
        .set_processing_options(&folder.id, &current.revision, None, Some(false))
        .unwrap();
    assert!(
        !store
            .get(&saved.id)
            .unwrap()
            .processing
            .face_matching_disabled
    );
    assert!(
        store
            .index_jobs(100)
            .unwrap()
            .iter()
            .all(|job| job.id != saved.id)
    );
    drop(store);
    let store = Store::open(data.path()).unwrap();
    let saved = lookup(&store, "folder/note.txt");
    assert!(saved.processing.indexing_disabled);
    assert!(!saved.processing.face_matching_disabled);
}

#[test]
fn moving_a_folder_out_of_a_paused_tree_resumes_discovered_children() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    fs::create_dir_all(data.path().join("files/paused/nested")).unwrap();
    let parent = lookup(&store, "paused");
    store
        .set_processing_options(&parent.id, &parent.revision, Some(true), Some(true))
        .unwrap();
    fs::write(
        data.path().join("files/paused/nested/note.txt"),
        "neworchard",
    )
    .unwrap();
    let child = lookup(&store, "paused/nested/note.txt");
    assert!(child.processing.indexing_disabled_by_parent);
    let nested = lookup(&store, "paused/nested");
    let root = store.get("").unwrap();
    store
        .move_entry(
            &nested.id,
            &nested.revision,
            &root.id,
            "resumed",
            &root.revision,
            &[],
        )
        .unwrap();
    store.observe_path("resumed/note.txt").unwrap();
    let moved = store.get(&child.id).unwrap();
    assert!(!moved.processing.indexing_disabled);
    assert!(!moved.processing.face_matching_disabled);
    assert!(
        store
            .index_jobs(100)
            .unwrap()
            .iter()
            .any(|job| job.id == child.id)
    );
    index_all(&store);
    assert_eq!(
        store
            .search("neworchard", &SearchFilter::default(), 10)
            .unwrap()
            .0
            .len(),
        1
    );
}

#[test]
fn processing_changes_enforce_vault_and_revision_guards() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    fs::create_dir(data.path().join("files/folder")).unwrap();
    fs::write(
        data.path().join("files/folder/private.txt"),
        "synthetic private",
    )
    .unwrap();
    let child = lookup(&store, "folder/private.txt");
    let folder = lookup(&store, "folder");
    store
        .set_entries_hidden(std::slice::from_ref(&child.id), true)
        .unwrap();
    store.with_vault_access(false, |store| {
        assert!(matches!(
            store.set_processing_options(&child.id, &child.revision, Some(true), None),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            store.set_processing_options(&folder.id, &folder.revision, Some(true), None),
            Err(Error::Conflict(_))
        ));
    });
    assert!(matches!(
        store.set_processing_options(&folder.id, "stale", None, Some(true)),
        Err(Error::Stale)
    ));
    assert!(matches!(
        store.set_processing_options(&folder.id, &folder.revision, None, None),
        Err(Error::Invalid(_))
    ));
}
