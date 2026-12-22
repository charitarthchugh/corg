use std::time::Duration;

use reqwest::Response;
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::support::{DETECTION, Installation, MODELS_SIZE, PIECE, RECOGNITION, Visitor};

async fn start_download(visitor: &Visitor) -> Response {
    let request = visitor.post("/api/photo-models/download");
    request.send().await.unwrap()
}

/// Waits until the models are in `state`, and returns what the Owner is
/// then shown.
async fn models_reach(owner: &Visitor, state: &str) -> Value {
    let reached = async {
        loop {
            let models = owner.get_json("/api/photo-models").await;
            if models["state"] == state {
                return models;
            }
            sleep(Duration::from_millis(5)).await;
        }
    };
    let waited = timeout(Duration::from_secs(10), reached).await;
    waited.unwrap_or_else(|_| panic!("the models were never {state}"))
}

#[tokio::test]
async fn the_owner_sees_that_the_models_are_not_installed_and_how_big_the_download_is() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    assert_eq!(
        owner.get_json("/api/photo-models").await,
        json!({
            "state": "not_installed",
            "version": "test-models-1",
            "size_bytes": MODELS_SIZE,
            "downloaded_bytes": 0,
            "error": null,
        })
    );
}

#[tokio::test]
async fn the_owner_downloads_the_models_and_sees_progress_while_it_runs() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    installation.model_source.hold();

    let started = start_download(&owner).await;

    assert_eq!(started.status(), 202);
    let models = models_reach(&owner, "downloading").await;
    assert_eq!(models["size_bytes"], MODELS_SIZE);
    let first_piece = async {
        while owner.get_json("/api/photo-models").await["downloaded_bytes"] != PIECE {
            sleep(Duration::from_millis(5)).await;
        }
    };
    timeout(Duration::from_secs(10), first_piece).await.unwrap();

    installation.model_source.release();

    assert_eq!(
        models_reach(&owner, "installed").await,
        json!({
            "state": "installed",
            "version": "test-models-1",
            "size_bytes": MODELS_SIZE,
            "downloaded_bytes": MODELS_SIZE,
            "error": null,
        })
    );
    assert_eq!(
        installation.model_source.requests(),
        [DETECTION, RECOGNITION]
    );
}

#[tokio::test]
async fn a_failed_download_can_be_retried_and_keeps_the_files_it_already_has() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    installation.model_source.be_unreachable(RECOGNITION);

    start_download(&owner).await;

    let models = models_reach(&owner, "failed").await;
    assert_eq!(
        models["error"],
        "recognition.onnx could not be downloaded: the source is unreachable."
    );

    installation.model_source.serve_right(RECOGNITION);
    assert_eq!(start_download(&owner).await.status(), 202);

    models_reach(&owner, "installed").await;
    assert_eq!(
        installation.model_source.requests(),
        [DETECTION, RECOGNITION, RECOGNITION]
    );
}

#[tokio::test]
async fn an_interrupted_download_can_be_retried() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    installation.model_source.cut_off(DETECTION);

    start_download(&owner).await;

    let models = models_reach(&owner, "failed").await;
    assert_eq!(
        models["error"],
        "detection.onnx could not be downloaded: the connection was cut off."
    );

    installation.model_source.serve_right(DETECTION);
    start_download(&owner).await;

    models_reach(&owner, "installed").await;
}

#[tokio::test]
async fn a_file_with_the_wrong_checksum_is_never_used() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    installation.model_source.serve_wrong(RECOGNITION);

    start_download(&owner).await;

    let models = models_reach(&owner, "failed").await;
    assert_eq!(
        models["error"],
        "recognition.onnx does not match its checksum, so it was not kept."
    );

    let installation = installation.restart().await;
    let owner = installation.owner().await;
    let models = owner.get_json("/api/photo-models").await;
    assert_eq!(models["state"], "not_installed");

    installation.model_source.serve_right(RECOGNITION);
    start_download(&owner).await;

    models_reach(&owner, "installed").await;
}

#[tokio::test]
async fn installed_models_survive_a_restart() {
    let installation = Installation::with_owner().await;
    start_download(&installation.owner().await).await;
    models_reach(&installation.owner().await, "installed").await;

    let installation = installation.restart().await;

    let models = installation
        .owner()
        .await
        .get_json("/api/photo-models")
        .await;
    assert_eq!(models["state"], "installed");
    assert_eq!(
        installation.model_source.requests(),
        [DETECTION, RECOGNITION]
    );
}

#[tokio::test]
async fn a_model_file_damaged_after_it_was_installed_is_not_used() {
    let installation = Installation::with_owner().await;
    start_download(&installation.owner().await).await;
    models_reach(&installation.owner().await, "installed").await;
    let folder = installation.data.path().join("photo-models/test-models-1");
    std::fs::write(folder.join(RECOGNITION), "damaged").unwrap();

    let installation = installation.restart().await;
    let owner = installation.owner().await;

    let models = owner.get_json("/api/photo-models").await;
    assert_eq!(models["state"], "not_installed");
    start_download(&owner).await;
    models_reach(&owner, "installed").await;
    assert_eq!(
        installation.model_source.requests(),
        [DETECTION, RECOGNITION, RECOGNITION]
    );
}

#[tokio::test]
async fn a_member_can_neither_see_nor_download_the_models() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;

    let seen = member.get("/api/photo-models").send().await.unwrap();
    let started = start_download(&member).await;

    assert_eq!(seen.status(), 403);
    assert_eq!(started.status(), 403);
    assert!(installation.model_source.requests().is_empty());
}

#[tokio::test]
async fn a_visitor_who_is_not_signed_in_cannot_download_the_models() {
    let installation = Installation::with_owner().await;

    let started = start_download(&installation.visitor()).await;

    assert_eq!(started.status(), 401);
    assert!(installation.model_source.requests().is_empty());
}
