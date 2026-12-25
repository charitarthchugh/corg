//! Starting on the database of an older Corg: the copy that Corg makes of
//! a SQLite database before it runs a migration.

use std::fs;

use tempfile::TempDir;

use crate::support::{
    Installation, NAME, PASSWORD, data_of_an_older_corg, put_back_database_of_an_older_corg,
};

/// The names of the copies of the database in a data folder, oldest first.
fn copies(data: &TempDir) -> Vec<String> {
    let Ok(files) = fs::read_dir(data.path().join("database-copies")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = files
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn a_sqlite_database_is_copied_before_a_migration_runs() {
    let installation = Installation::start_in(data_of_an_older_corg())
        .await
        .unwrap();

    let owner = installation.owner().await;
    assert_eq!(
        owner
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let copies = copies(&installation.data);
    assert_eq!(copies.len(), 1, "{copies:?}");

    // The copy is the database as it was: a Corg that starts on it has
    // the same migrations to run, so it makes a copy too, and finds the
    // same household in it.
    let from_copy = TempDir::new().unwrap();
    let copy = installation
        .data
        .path()
        .join("database-copies")
        .join(&copies[0]);
    fs::copy(copy, from_copy.path().join("corg.db")).unwrap();
    let from_copy = Installation::start_in(from_copy).await.unwrap();
    assert_eq!(self::copies(&from_copy.data).len(), 1);
    let owner = from_copy.visitor();
    assert_eq!(owner.sign_in(NAME, PASSWORD).await.status(), 200);
    assert_eq!(
        owner
            .get_json("/api/purchases")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn no_copy_is_made_when_there_is_no_migration_to_run() {
    let installation = Installation::start_in(data_of_an_older_corg())
        .await
        .unwrap();
    let made = copies(&installation.data);

    let installation = installation.restart().await;

    assert_eq!(copies(&installation.data), made);
    // A new installation has nothing to copy.
    let new = Installation::on_sqlite().await;
    assert_eq!(copies(&new.data), Vec::<String>::new());
}

#[tokio::test]
async fn corg_does_not_start_or_migrate_when_the_copy_fails() {
    let data = data_of_an_older_corg();
    // A file where the folder of the copies belongs.
    let in_the_way = data.path().join("database-copies");
    fs::write(&in_the_way, b"").unwrap();

    let (data, said) = Installation::start_in(data).await.err().unwrap();

    assert!(
        said.starts_with(
            "Corg did not start, because it could not copy the database before a migration"
        ),
        "{said}"
    );
    // Nothing was migrated: once the copy can be made, it is made.
    fs::remove_file(in_the_way).unwrap();
    let installation = Installation::start_in(data).await.unwrap();
    assert_eq!(copies(&installation.data).len(), 1);
    installation.owner().await;
}

#[tokio::test]
async fn corg_keeps_the_last_three_copies_of_the_database() {
    let mut installation = Installation::start_in(data_of_an_older_corg())
        .await
        .unwrap();
    let first = copies(&installation.data);
    for _ in 0..3 {
        put_back_database_of_an_older_corg(&installation.data);
        installation = installation.restart().await;
    }

    let kept = copies(&installation.data);

    assert_eq!(kept.len(), 3, "{kept:?}");
    assert!(!kept.contains(&first[0]), "{kept:?}");
    assert!(kept.iter().all(|copy| copy > &first[0]), "{kept:?}");
}

#[tokio::test]
async fn a_purchase_imported_by_an_older_corg_points_to_no_document() {
    let installation = Installation::start_in(data_of_an_older_corg())
        .await
        .unwrap();
    let owner = installation.owner().await;

    let purchases = owner.get_json("/api/purchases").await;

    let path = format!("/api/purchases/{}", purchases[0]["id"]);
    let purchase = owner.get_json(&path).await;
    assert!(purchase["receipt_number"].is_string());
    assert_eq!(purchase["read_from_document_id"], serde_json::Value::Null);
    let documents = owner.get_json(&format!("{path}/documents")).await;
    assert_eq!(documents.as_array().unwrap().len(), 1);
}
