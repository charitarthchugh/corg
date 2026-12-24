use reqwest::Response;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::support::{Installation, NAME, Page, Visitor};

#[tokio::test]
async fn a_household_can_record_several_memberships_and_rename_them() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    assert_eq!(owner.get_json("/api/memberships").await, json!([]));

    let added = owner
        .post("/api/memberships")
        .json(&json!({ "name": " Robin's Executive " }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), 201);
    let first: Value = added.json().await.unwrap();
    assert_eq!(first["name"], "Robin's Executive");
    let second = owner.add_membership("Sam's Gold Star").await;

    let renamed = owner
        .patch(&format!("/api/memberships/{second}"))
        .json(&json!({ "name": "Sam's Business" }))
        .send()
        .await
        .unwrap();
    assert_eq!(renamed.status(), 200);

    assert_eq!(
        owner.get_json("/api/memberships").await,
        json!([
            { "id": first["id"], "name": "Robin's Executive", "cardholders": [] },
            { "id": second, "name": "Sam's Business", "cardholders": [] },
        ])
    );
}

#[tokio::test]
async fn a_membership_is_not_a_sign_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    owner.add_membership("Sam's Gold Star").await;

    assert_eq!(owner.get_json("/api/me").await["name"], NAME);
    let response = installation
        .visitor()
        .sign_in("Sam's Gold Star", "any password")
        .await;
    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn a_membership_needs_a_name() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;

    let added = owner.post("/api/memberships").json(&json!({ "name": " " }));
    let renamed = owner
        .patch(&format!("/api/memberships/{membership}"))
        .json(&json!({ "name": "" }));

    assert_eq!(added.send().await.unwrap().status(), 422);
    assert_eq!(renamed.send().await.unwrap().status(), 422);
    assert_eq!(
        owner.get_json("/api/memberships").await,
        json!([{ "id": membership, "name": "Gold Star", "cardholders": [] }])
    );
}

#[tokio::test]
async fn renaming_a_membership_that_does_not_exist_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let renamed = owner
        .patch("/api/memberships/41")
        .json(&json!({ "name": "Gold Star" }))
        .send()
        .await
        .unwrap();

    assert_eq!(renamed.status(), 404);
}

#[tokio::test]
async fn memberships_are_refused_to_people_who_are_not_signed_in() {
    let installation = Installation::with_owner().await;
    let visitor = installation.visitor();
    let name = json!({ "name": "Gold Star" });

    for request in [
        visitor.get("/api/memberships"),
        visitor.post("/api/memberships").json(&name),
        visitor.patch("/api/memberships/1").json(&name),
        visitor.put("/api/memberships/1/cardholders/1"),
        visitor.delete("/api/memberships/1/cardholders/1"),
    ] {
        assert_eq!(request.send().await.unwrap().status(), 401);
    }
}

/// The id of the person called `name`, as the Owner sees it.
async fn person_id(owner: &Visitor, name: &str) -> i64 {
    let people = owner.get_json("/api/people").await;
    let mut people = people.as_array().unwrap().iter();
    let person = people.find(|person| person["name"] == name);
    person.unwrap()["id"].as_i64().unwrap()
}

/// Puts a person on a membership as a Cardholder.
async fn put_on(person: &Visitor, membership: i64, cardholder: i64) -> Response {
    let path = format!("/api/memberships/{membership}/cardholders/{cardholder}");
    person.put(&path).send().await.unwrap()
}

/// The names of the Cardholders on each membership, by the membership's name.
async fn cardholders(person: &Visitor) -> Value {
    let memberships = person.get_json("/api/memberships").await;
    let memberships = memberships.as_array().unwrap().iter();
    memberships
        .map(|membership| {
            let cardholders = membership["cardholders"].as_array().unwrap().iter();
            let names: Vec<&Value> = cardholders.map(|cardholder| &cardholder["name"]).collect();
            (
                membership["name"].as_str().unwrap().to_owned(),
                json!(names),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

#[tokio::test]
async fn people_in_the_household_can_be_cardholders_on_several_memberships() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    let (robin_id, sam_id) = (
        person_id(&owner, NAME).await,
        person_id(&owner, "Sam").await,
    );
    let gold = owner.add_membership("Gold Star").await;
    let executive = owner.add_membership("Executive").await;

    let put = put_on(&owner, gold, sam_id).await;
    assert_eq!(put.status(), 200);
    let put: Value = put.json().await.unwrap();
    assert_eq!(
        put,
        json!({ "id": gold, "name": "Gold Star", "cardholders": [{ "id": sam_id, "name": "Sam" }] })
    );
    // A Member can do it too, and putting someone on again changes nothing.
    assert_eq!(put_on(&sam, gold, robin_id).await.status(), 200);
    assert_eq!(put_on(&sam, gold, robin_id).await.status(), 200);
    assert_eq!(put_on(&owner, executive, sam_id).await.status(), 200);

    assert_eq!(
        cardholders(&sam).await,
        json!({ "Gold Star": [NAME, "Sam"], "Executive": ["Sam"] })
    );
}

/// Takes a Cardholder off a membership.
async fn take_off(person: &Visitor, membership: i64, cardholder: i64) -> Response {
    let path = format!("/api/memberships/{membership}/cardholders/{cardholder}");
    person.delete(&path).send().await.unwrap()
}

#[tokio::test]
async fn a_membership_has_at_most_two_cardholders() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    installation.member("Sam").await;
    installation.member("Alex").await;
    let robin = person_id(&owner, NAME).await;
    let sam = person_id(&owner, "Sam").await;
    let alex = person_id(&owner, "Alex").await;
    let gold = owner.add_membership("Gold Star").await;
    assert_eq!(put_on(&owner, gold, robin).await.status(), 200);
    assert_eq!(put_on(&owner, gold, sam).await.status(), 200);

    let third = put_on(&owner, gold, alex).await;

    assert_eq!(third.status(), 409);
    let third: Value = third.json().await.unwrap();
    assert_eq!(
        third["error"],
        "A membership has at most two cardholders. Remove one first."
    );
    assert_eq!(
        cardholders(&owner).await,
        json!({ "Gold Star": [NAME, "Sam"] })
    );
    // Someone who is on it already is not a third.
    assert_eq!(put_on(&owner, gold, sam).await.status(), 200);
}

#[tokio::test]
async fn a_cardholder_can_be_taken_off_to_make_room_for_another() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    installation.member("Alex").await;
    let robin_id = person_id(&owner, NAME).await;
    let sam_id = person_id(&owner, "Sam").await;
    let alex_id = person_id(&owner, "Alex").await;
    let gold = owner.add_membership("Gold Star").await;
    let executive = owner.add_membership("Executive").await;
    for (membership, person) in [(gold, robin_id), (gold, sam_id), (executive, sam_id)] {
        assert_eq!(put_on(&owner, membership, person).await.status(), 200);
    }

    assert_eq!(take_off(&sam, gold, sam_id).await.status(), 204);

    assert_eq!(
        cardholders(&owner).await,
        json!({ "Gold Star": [NAME], "Executive": ["Sam"] })
    );
    // Taking off someone who is not on it changes nothing.
    assert_eq!(take_off(&owner, gold, sam_id).await.status(), 204);
    assert_eq!(put_on(&owner, gold, alex_id).await.status(), 200);
    assert_eq!(
        cardholders(&owner).await,
        json!({ "Gold Star": [NAME, "Alex"], "Executive": ["Sam"] })
    );
}

#[tokio::test]
async fn only_people_in_the_household_are_cardholders_and_only_on_its_memberships() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let robin = person_id(&owner, NAME).await;
    let gold = owner.add_membership("Gold Star").await;

    assert_eq!(put_on(&owner, gold, 41).await.status(), 404);
    assert_eq!(put_on(&owner, 41, robin).await.status(), 404);
    assert_eq!(take_off(&owner, 41, robin).await.status(), 404);

    assert_eq!(cardholders(&owner).await, json!({ "Gold Star": [] }));
}

#[tokio::test]
async fn removing_a_person_from_the_household_takes_them_off_their_memberships() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    installation.member("Sam").await;
    installation.member("Alex").await;
    let robin = person_id(&owner, NAME).await;
    let sam = person_id(&owner, "Sam").await;
    let alex = person_id(&owner, "Alex").await;
    let gold = owner.add_membership("Gold Star").await;
    let executive = owner.add_membership("Executive").await;
    for (membership, person) in [(gold, robin), (gold, sam), (executive, sam)] {
        assert_eq!(put_on(&owner, membership, person).await.status(), 200);
    }

    let removed = owner.delete(&format!("/api/people/{sam}")).send().await;

    assert_eq!(removed.unwrap().status(), 204);
    assert_eq!(
        cardholders(&owner).await,
        json!({ "Gold Star": [NAME], "Executive": [] })
    );
    assert_eq!(put_on(&owner, gold, alex).await.status(), 200);
}

#[tokio::test]
async fn a_membership_never_gets_a_third_cardholder_from_requests_at_the_same_moment() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let mut people = vec![person_id(&owner, NAME).await];
    for name in ["Sam", "Alex", "Kim", "Lee"] {
        installation.member(name).await;
        people.push(person_id(&owner, name).await);
    }
    let gold = owner.add_membership("Gold Star").await;

    let mut attempts = JoinSet::new();
    for person in people {
        let put = owner.put(&format!("/api/memberships/{gold}/cardholders/{person}"));
        attempts.spawn(async move { put.send().await.unwrap().status().as_u16() });
    }
    let mut statuses = attempts.join_all().await;

    statuses.sort_unstable();
    assert_eq!(statuses, [200, 200, 409, 409, 409]);
    let memberships = owner.get_json("/api/memberships").await;
    assert_eq!(memberships[0]["cardholders"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn the_memberships_page_puts_cardholders_on_and_takes_them_off() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let sam = installation.member("Sam").await;
    installation.member("Alex").await;
    let robin_id = person_id(&owner, NAME).await.to_string();
    let sam_id = person_id(&owner, "Sam").await.to_string();
    let alex_id = person_id(&owner, "Alex").await.to_string();
    let gold = owner.add_membership("Gold Star").await;
    owner.add_membership("Executive").await;
    let on_gold = format!("/memberships/{gold}/cardholders");
    let choices = format!("form[action='{on_gold}'] option:not([disabled])");
    let both = format!("{NAME} Cardholder");

    // A Member sees everyone in the household to choose from.
    let page = Page::open(&sam, "/memberships").await;
    assert!(page.texts(".cardholder").is_empty());
    assert_eq!(page.texts(&choices), [NAME, "Sam", "Alex"]);
    let page = page.submit(&sam, &on_gold, &[("person_id", &sam_id)]).await;
    assert_eq!((page.status, page.path.as_str()), (200, "/memberships"));
    assert_eq!(page.texts(".cardholder .row-text"), ["Sam Cardholder"]);
    assert_eq!(page.texts(&choices), [NAME, "Alex"]);

    // With two Cardholders there is no way to put on a third.
    let page = page
        .submit(&sam, &on_gold, &[("person_id", &robin_id)])
        .await;
    assert_eq!(
        page.texts(".cardholder .row-text"),
        [both.as_str(), "Sam Cardholder"]
    );
    assert!(page.texts(&choices).is_empty());
    assert_eq!(
        page.texts(".rows > p"),
        ["A membership has at most two cardholders"]
    );
    let third = sam.post(&on_gold).form(&[("person_id", &alex_id)]);
    let refused = Page::read(third.send().await.unwrap()).await;
    assert_eq!(refused.status, 409);
    assert_eq!(
        refused.texts("[role=alert]"),
        ["A membership has at most two cardholders. Remove one first."]
    );
    assert_eq!(
        refused.texts(".cardholder .row-text"),
        [both.as_str(), "Sam Cardholder"]
    );

    let page = page
        .press(&sam, &format!("{on_gold}/{robin_id}/remove"))
        .await;
    assert_eq!((page.status, page.path.as_str()), (200, "/memberships"));
    assert_eq!(page.texts(".cardholder .row-text"), ["Sam Cardholder"]);
    assert_eq!(page.texts(&choices), [NAME, "Alex"]);
    assert_eq!(
        cardholders(&owner).await,
        json!({ "Gold Star": ["Sam"], "Executive": [] })
    );
}

#[tokio::test]
async fn cardholders_are_refused_in_the_pages_to_people_who_are_not_signed_in() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let gold = owner.add_membership("Gold Star").await;
    let robin = person_id(&owner, NAME).await;
    assert_eq!(put_on(&owner, gold, robin).await.status(), 200);
    let visitor = installation.visitor();
    let on_gold = format!("/memberships/{gold}/cardholders");

    let put = visitor.post(&on_gold).form(&[("person_id", "1")]);
    let put = Page::read(put.send().await.unwrap()).await;
    let taken_off = visitor.post(&format!("{on_gold}/{robin}/remove"));
    let taken_off = Page::read(taken_off.send().await.unwrap()).await;

    assert_eq!(put.path, "/sign-in");
    assert_eq!(taken_off.path, "/sign-in");
    assert_eq!(cardholders(&owner).await, json!({ "Gold Star": [NAME] }));
}
