use serde_json::{Value, json};

use crate::support::Installation;

#[tokio::test]
async fn the_owner_can_view_and_change_the_household_name() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    assert_eq!(
        owner.get_json("/api/settings").await,
        json!({ "household_name": "" })
    );

    let changed = owner
        .put("/api/settings")
        .json(&json!({ "household_name": " The Lees " }))
        .send()
        .await
        .unwrap();

    assert_eq!(changed.status(), 200);
    let lees = json!({ "household_name": "The Lees" });
    assert_eq!(changed.json::<Value>().await.unwrap(), lees);
    assert_eq!(owner.get_json("/api/settings").await, lees);
}

#[tokio::test]
async fn a_household_name_of_more_than_100_characters_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let change = |length| {
        owner
            .put("/api/settings")
            .json(&json!({ "household_name": "é".repeat(length) }))
            .send()
    };

    assert_eq!(change(101).await.unwrap().status(), 422);
    assert_eq!(owner.get_json("/api/settings").await["household_name"], "");
    assert_eq!(change(100).await.unwrap().status(), 200);
}
