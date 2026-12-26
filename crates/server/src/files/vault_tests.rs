use super::super::ai_client::FaceEmbedding;
use super::*;

fn lookup(store: &Store, path: &str) -> Resource {
    let segments = path.split('/').map(str::to_owned).collect::<Vec<_>>();
    store.get_path("", &segments).unwrap()
}

#[test]
fn photo_face_details_recheck_visibility_revisions_and_group_representatives() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    for path in ["public.png", "private.png"] {
        fs::write(data.path().join("files").join(path), b"synthetic photo").unwrap();
        store.observe_path(path).unwrap();
    }
    let jobs = store.index_jobs(24).unwrap();
    let documents = jobs
        .iter()
        .map(|job| {
            (
                Job {
                    id: job.id.clone(),
                    path: job.path.clone(),
                    revision: job.revision.clone(),
                },
                Document::read(&store.files_root(), job, None).unwrap(),
            )
        })
        .collect();
    store.write_index_batch(documents).unwrap();
    let public = lookup(&store, "public.png");
    let private = lookup(&store, "private.png");
    let (_, _, scanned) = store
        .photo_faces(&public.id, &public.revision, false, false)
        .unwrap();
    assert!(!scanned);
    for (index, job) in jobs.iter().enumerate() {
        let mut vector = vec![0.0; super::super::ai_client::FACE_DIMENSIONS];
        vector[index] = 1.0;
        store
            .save_face_scan(
                job,
                "synthetic-v1",
                Some(&[index as u8; 32]),
                vec![FaceEmbedding {
                    bounds: [0.1, 0.1, 0.3, 0.4],
                    vector,
                    ..Default::default()
                }],
            )
            .unwrap();
    }
    let (faces, groups, scanned) = store
        .photo_faces(&public.id, &public.revision, false, false)
        .unwrap();
    assert!(scanned);
    assert_eq!(faces.len(), 1);
    assert_eq!(groups.len(), 2);
    assert!(matches!(
        store.photo_faces(&public.id, "stale", false, false),
        Err(Error::Stale)
    ));
    store
        .set_entries_hidden(std::slice::from_ref(&private.id), true)
        .unwrap();
    store.with_vault_access(false, |store| {
        assert!(matches!(
            store.photo_faces(&private.id, &private.revision, false, false),
            Err(Error::NotFound)
        ));
        let (_, groups, _) = store
            .photo_faces(&public.id, &public.revision, false, false)
            .unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].0, faces[0].group_id);
    });
    fs::write(
        data.path().join("files/private.png"),
        b"changed image bytes",
    )
    .unwrap();
    let (_, groups, _) = store
        .photo_faces(&public.id, &public.revision, false, false)
        .unwrap();
    assert_eq!(
        groups.len(),
        1,
        "stale groups must not be exposed even while unlocked"
    );
}

#[test]
fn face_input_reads_enforce_the_configured_limit_before_reading_contents() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    fs::write(data.path().join("files/limit.mp4"), b"0123456789").unwrap();
    let entry = lookup(&store, "limit.mp4");
    use super::super::semantic::{ImageRead, read_bounded_file};
    assert!(matches!(
        read_bounded_file(
            &store.files_root(),
            &entry.id,
            "limit.mp4",
            &entry.revision,
            9
        )
        .unwrap(),
        ImageRead::Unsupported
    ));
    assert!(
        matches!(read_bounded_file(&store.files_root(), &entry.id, "limit.mp4", &entry.revision, 10).unwrap(), ImageRead::Ready(bytes, _) if bytes.len() == 10)
    );
    assert!(matches!(
        read_bounded_file(&store.files_root(), &entry.id, "limit.mp4", "stale", 100).unwrap(),
        ImageRead::Stale
    ));
}

#[test]
fn vault_visibility_survives_restart_and_paginates_visible_items() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let files = data.path().join("files");
    fs::create_dir(files.join("second")).unwrap();
    for path in ["first.txt", "second/contents.txt", "second-extra.txt"] {
        fs::write(files.join(path), b"synthetic content").unwrap();
    }

    let direct = lookup(&store, "second");
    let child = lookup(&store, "second/contents.txt");
    let original_cursor = store
        .with_vault_access(false, |store| store.list("", 1, ""))
        .unwrap()
        .next;
    store
        .set_entries_hidden(std::slice::from_ref(&direct.id), true)
        .unwrap();
    assert!(matches!(
        store.with_vault_access(false, |store| store.list("", 1, &original_cursor)),
        Err(Error::Stale)
    ));
    drop(store);

    let store = Store::open(data.path()).unwrap();
    assert!(store.get(&direct.id).unwrap().hidden);
    assert!(store.get(&child.id).unwrap().hidden);
    store.with_vault_access(false, |store| {
        let first = store.list("", 1, "").unwrap();
        assert_eq!(first.total, 2);
        assert_eq!(first.entries[0].name, "first.txt");
        let second = store.list("", 1, &first.next).unwrap();
        assert_eq!(second.total, 2);
        assert_eq!(second.entries[0].name, "second-extra.txt");
        assert!(second.next.is_empty());
        assert!(matches!(store.get(&direct.id), Err(Error::NotFound)));
        assert!(matches!(
            store.get_path("", &["second".to_owned(), "contents.txt".to_owned()]),
            Err(Error::NotFound)
        ));
        assert!(matches!(store.download(&child.id), Err(Error::NotFound)));

        let changes = store.changes(0, 100).unwrap();
        assert!(
            changes
                .iter()
                .all(|change| { change.entry_id != direct.id && change.entry_id != child.id })
        );
        let root = store.get("").unwrap();
        assert!(changes.iter().any(|change| {
            change.kind == Action::VisibilityChanged as i32 && change.entry_id == root.id
        }));
    });
    store
        .set_entries_hidden(std::slice::from_ref(&direct.id), false)
        .unwrap();
    let child = store
        .with_vault_access(false, |store| store.get(&child.id))
        .unwrap();
    assert!(!child.hidden);

    store
        .set_entries_hidden(std::slice::from_ref(&direct.id), true)
        .unwrap();
    fs::remove_dir_all(files.join("second")).unwrap();
    store.prune_index("", 100).unwrap();
    let changes = store
        .with_vault_access(false, |store| store.changes(0, 100))
        .unwrap();
    assert!(
        changes
            .iter()
            .all(|change| { change.entry_id != direct.id && change.entry_id != child.id })
    );
}

#[test]
fn moves_upload_destinations_and_trash_follow_vault_visibility() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let files = data.path().join("files");
    fs::create_dir(files.join("private")).unwrap();
    fs::write(files.join("fixture.txt"), b"synthetic content").unwrap();
    let private = lookup(&store, "private");
    let public = lookup(&store, "fixture.txt");
    let upload = store
        .upload_target(&private.id, "incoming.txt", &private.revision, "")
        .unwrap();
    store
        .set_entries_hidden(std::slice::from_ref(&private.id), true)
        .unwrap();
    assert!(matches!(
        store.with_vault_access(false, |store| store.authorize_upload_target(&upload)),
        Err(Error::NotFound)
    ));
    let moved = store
        .move_entry(
            &public.id,
            &public.revision,
            &private.id,
            &public.name,
            &private.revision,
            &[],
        )
        .unwrap();
    assert!(moved.hidden);
    assert!(matches!(
        store.with_vault_access(false, |store| store.get(&moved.id)),
        Err(Error::NotFound)
    ));

    let trashed = store.trash(&moved.id, &moved.revision).unwrap();
    assert!(trashed.hidden);
    assert_eq!(
        store
            .with_vault_access(false, |store| store.list_trash(10, ""))
            .unwrap()
            .total,
        0
    );
    let restored = store.restore(&trashed.id, &trashed.revision, &[]).unwrap();
    assert!(restored.hidden);
    store
        .set_entries_hidden(std::slice::from_ref(&restored.id), true)
        .unwrap();
    let root = store.get("").unwrap();
    let moved = store
        .move_entry(
            &restored.id,
            &restored.revision,
            &root.id,
            &restored.name,
            &root.revision,
            &[],
        )
        .unwrap();
    assert!(!moved.hidden);
    assert!(
        store
            .with_vault_access(false, |store| store.download(&moved.id))
            .is_ok()
    );
}

#[test]
fn locked_mutations_cannot_see_or_replace_hidden_destinations() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let files = data.path().join("files");
    fs::write(files.join("secret.txt"), b"vault fixture").unwrap();
    fs::create_dir(files.join("public")).unwrap();
    fs::write(files.join("public/file.txt"), b"public fixture").unwrap();
    fs::write(files.join("public/secret.txt"), b"another vault fixture").unwrap();
    let secret = lookup(&store, "secret.txt");
    let public = lookup(&store, "public/file.txt");
    let public_folder = lookup(&store, "public");
    let secret_in_folder = lookup(&store, "public/secret.txt");
    let root = store.get("").unwrap();
    store
        .set_entries_hidden(&[secret.id.clone(), secret_in_folder.id], true)
        .unwrap();
    store.with_vault_access(false, |store| {
        assert!(matches!(
            store.move_entry(
                &public.id,
                &public.revision,
                &root.id,
                &secret.name,
                &root.revision,
                &[]
            ),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            store.plan_copy(
                &public.id,
                &public.revision,
                &root.id,
                &secret.name,
                &root.revision,
                ""
            ),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            store.upload_target(&root.id, &secret.name, &root.revision, ""),
            Err(Error::NotFound)
        ));
        assert!(matches!(
            store.set_entries_hidden(std::slice::from_ref(&secret.id), false),
            Err(Error::Forbidden)
        ));
        assert!(matches!(
            store.trash(&public_folder.id, &public_folder.revision),
            Err(Error::Conflict(_))
        ));
    });
    assert_eq!(
        fs::read(files.join("secret.txt")).unwrap(),
        b"vault fixture"
    );
}
