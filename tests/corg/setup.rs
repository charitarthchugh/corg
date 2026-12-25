use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::support::{Installation, NAME, PASSWORD};

#[tokio::test]
async fn completing_setup_creates_the_owner() {
    let installation = Installation::new().await;
    let visitor = installation.visitor();
    assert_eq!(
        visitor.get_json("/api/setup").await,
        json!({ "needed": true })
    );

    let response = visitor.set_up(NAME, PASSWORD).await;

    assert_eq!(response.status(), 201);
    let person: Value = response.json().await.unwrap();
    assert_eq!(person, json!({ "name": NAME, "role": "owner" }));
    assert_eq!(
        visitor.get_json("/api/setup").await,
        json!({ "needed": false })
    );
}

#[tokio::test]
async fn setup_is_refused_once_there_is_an_owner() {
    let installation = Installation::with_owner().await;

    let response = installation
        .visitor()
        .set_up("Intruder", "another password")
        .await;

    assert_eq!(response.status(), 409);
}

#[tokio::test]
async fn only_one_of_several_people_setting_up_at_once_becomes_the_owner() {
    let installation = Installation::new().await;
    let mut attempts = JoinSet::new();
    for number in 0..8 {
        let visitor = installation.visitor();
        attempts.spawn(async move {
            let name = format!("Person {number}");
            visitor.set_up(&name, PASSWORD).await.status().as_u16()
        });
    }

    let mut statuses = attempts.join_all().await;

    statuses.sort();
    assert_eq!(statuses, [201, 409, 409, 409, 409, 409, 409, 409]);
}

#[tokio::test]
async fn setup_needs_a_name_and_a_password_of_at_least_8_characters() {
    let installation = Installation::new().await;
    let visitor = installation.visitor();

    assert_eq!(visitor.set_up("  ", PASSWORD).await.status(), 422);
    assert_eq!(visitor.set_up(NAME, "7 chars").await.status(), 422);

    assert_eq!(
        visitor.get_json("/api/setup").await,
        json!({ "needed": true })
    );
}
