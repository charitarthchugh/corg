//! A smoke test of the pages. The rules behind them are tested through the API.

use serde_json::json;

use crate::support::{DETECTION, Installation, NAME, PASSWORD, Page};

#[tokio::test]
async fn a_new_installation_can_be_set_up_and_signed_in_to() {
    let installation = Installation::new().await;
    let owner = installation.visitor();

    let page = Page::open(&owner, "/").await;
    assert_eq!(page.path, "/setup");

    let page = page
        .submit_only(&owner, &[("name", NAME), ("password", PASSWORD)])
        .await;
    assert_eq!(
        (page.status, page.path.as_str()),
        (200, "/setup/photo-reading")
    );
    assert!(page.text().contains("The download is 4 KB."));

    let page = page.follow(&owner, "Skip for Now").await;
    assert_eq!((page.status, page.path.as_str()), (200, "/"));
    assert!(page.text().contains("Signed in as Robin"));
    assert!(installation.model_source.requests().is_empty());

    let page = page.submit_only(&owner, &[]).await;
    assert_eq!(page.path, "/sign-in");
    let page_after_signing_out = Page::open(&owner, "/").await;
    assert_eq!(page_after_signing_out.path, "/sign-in");

    let page = page
        .submit_only(&owner, &[("name", NAME), ("password", "wrong password")])
        .await;
    assert_eq!(page.status, 401);
    assert!(page.text().contains("The name or password is wrong."));

    let page = page
        .submit_only(&owner, &[("name", NAME), ("password", PASSWORD)])
        .await;
    assert_eq!((page.status, page.path.as_str()), (200, "/"));
}

#[tokio::test]
async fn the_setup_page_is_refused_once_there_is_an_owner() {
    let installation = Installation::new().await;
    let latecomer = installation.visitor();
    let page = Page::open(&latecomer, "/setup").await;
    installation.visitor().set_up(NAME, PASSWORD).await;

    let refusal = page
        .submit_only(&latecomer, &[("name", "Late"), ("password", PASSWORD)])
        .await;
    assert_eq!(refusal.status, 409);
    assert!(refusal.text().contains("Corg is already set up."));

    let page = Page::open(&latecomer, "/setup").await;
    assert_eq!(page.path, "/sign-in");
}

#[tokio::test]
async fn the_owner_can_manage_people_and_settings() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let home = Page::open(&owner, "/").await;
    let people = home.follow(&owner, "People").await;
    let people = people
        .submit(
            &owner,
            "/people",
            &[("name", "Sam"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!((people.status, people.path.as_str()), (200, "/people"));
    assert!(people.text().contains("Sam (Member)"));
    assert!(people.text().contains("Robin (Owner)"));
    let sam = installation.visitor();
    assert_eq!(sam.sign_in("Sam", PASSWORD).await.status(), 200);
    assert!(!Page::open(&sam, "/").await.text().contains("People"));

    let taken = people
        .submit(
            &owner,
            "/people",
            &[("name", "Sam"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(taken.status, 409);
    assert!(taken.text().contains("Someone already has that name."));

    let people = people.submit(&owner, "/people/2/remove", &[]).await;
    assert_eq!((people.status, people.path.as_str()), (200, "/people"));
    assert!(!people.text().contains("Sam"));
    assert_eq!(Page::open(&sam, "/").await.path, "/sign-in");

    let settings = home.follow(&owner, "Settings").await;
    let settings = settings
        .submit(&owner, "/settings", &[("household_name", "The Lees")])
        .await;
    assert_eq!(
        (settings.status, settings.path.as_str()),
        (200, "/settings")
    );
    assert!(Page::open(&owner, "/").await.text().contains("The Lees"));
}

#[tokio::test]
async fn the_owner_can_download_the_photo_reading_models_during_setup() {
    let installation = Installation::new().await;
    let owner = installation.visitor();
    let page = Page::open(&owner, "/setup").await;
    let page = page
        .submit_only(&owner, &[("name", NAME), ("password", PASSWORD)])
        .await;
    installation.model_source.hold();

    let page = page
        .submit(&owner, "/photo-models/download", &[("from", "setup")])
        .await;

    assert_eq!(
        (page.status, page.path.as_str()),
        (200, "/setup/photo-reading")
    );
    assert!(page.text().contains("Downloading the photo-reading models"));
    assert!(page.text().contains("of 4 KB"));

    installation.model_source.release();
    let progress = page.refreshed_part(&owner, "The photo-reading models are installed.");
    let progress = progress.await;
    let home = progress.follow(&owner, "Finish Setup").await;
    assert_eq!(home.path, "/");
    let settings = home.follow(&owner, "Settings").await;
    let installed = "The photo-reading models are installed.";
    assert!(settings.text().contains(installed));
}

#[tokio::test]
async fn the_owner_can_download_the_photo_reading_models_from_settings_and_retry() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let settings = Page::open(&owner, "/settings").await;
    let not_installed = "The photo-reading models are not installed.";
    assert!(settings.text().contains(not_installed));
    assert!(settings.text().contains("The download is 4 KB."));
    installation.model_source.be_unreachable(DETECTION);

    let settings = settings
        .submit(&owner, "/photo-models/download", &[("from", "settings")])
        .await;

    assert_eq!(
        (settings.status, settings.path.as_str()),
        (200, "/settings")
    );
    let failed = "The download failed: detection.onnx could not be downloaded";
    let settings = Page::open_until(&owner, "/settings", failed).await;

    installation.model_source.serve_right(DETECTION);
    let settings = settings
        .submit(&owner, "/photo-models/download", &[("from", "settings")])
        .await;

    assert_eq!(settings.path, "/settings");
    Page::open_until(
        &owner,
        "/settings",
        "The photo-reading models are installed.",
    )
    .await;
}

#[tokio::test]
async fn a_member_cannot_reach_the_photo_reading_models() {
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;

    let step = Page::open(&member, "/setup/photo-reading").await;
    let part = Page::open(&member, "/photo-models").await;
    let started = member.post("/photo-models/download");
    let started = started.form(&[("from", "settings")]).send().await.unwrap();

    assert_eq!(step.status, 403);
    assert_eq!(part.status, 403);
    assert_eq!(started.status(), 403);
    assert!(installation.model_source.requests().is_empty());
}

#[tokio::test]
async fn the_dashboard_leads_a_new_household_to_its_first_steps_and_then_shows_its_figures() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let new = Page::open(&owner, "/").await;
    assert_eq!(new.texts("h1"), ["Dashboard"]);
    assert_eq!(new.texts(".status-title"), ["Welcome to Corg"]);
    assert_eq!(
        new.links(".steps a"),
        [
            "/memberships",
            "/import",
            "/purchases/new",
            "/settings#photo-models"
        ]
    );
    assert!(new.texts(".tile").is_empty());

    let membership = owner.add_membership("Gold Star").await;
    let purchase = json!({
        "purchased_on": "2026-01-15",
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": [
            { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 2, "price_cents": 103398, "discount_cents": 600 },
            { "item_number": "7654321", "name": "Paper Towels", "quantity": 1, "price_cents": 1999 },
        ],
        "tax_cents": 205,
        "total_cents": 105002,
    });
    let recorded = owner.post("/api/purchases").json(&purchase).send().await;
    assert_eq!(recorded.unwrap().status(), 201);

    let page = Page::open(&owner, "/").await;
    assert!(page.texts(".status-title").is_empty());
    assert_eq!(
        page.texts(".tile"),
        [
            "Needs Review 0 Nothing to check",
            "Unmatched Return Lines 0 Every return line is matched",
            "Online Order Lines on the Way 0 0 Ordered, 0 Shipped",
            "Price Paid This Month $1,047.97 By the date of the purchase",
            "Price Paid This Year $1,047.97 Since 1 January",
            "Refunds This Year $0.00 $0.00 this month",
            "Price Adjustments This Year $0.00 $0.00 this month",
            "Products Kept 2 Received and not returned",
            "Quantity Kept 3 Across all those products",
        ]
    );
    assert_eq!(
        page.texts(".boxed-list li"),
        [
            "Seattle 2026-01-15 · Gold Star $1,050.02",
            "All Purchases",
            "No return is recorded yet.",
            "All Returns",
        ]
    );
    let opened = page.follow(&owner, "All Purchases").await;
    assert_eq!(opened.path, "/purchases");
}

#[tokio::test]
async fn only_the_owner_has_people_and_settings_among_the_destinations() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let for_everyone = [
        "/",
        "/purchases",
        "/returns",
        "/kept",
        "/needs-review",
        "/returns/unmatched",
        "/import",
        "/extension",
        "/memberships",
        "/categories",
        "/trash",
    ];

    for path in ["/", "/purchases", "/trash"] {
        let page = Page::open(&member, path).await;
        assert_eq!(page.links("nav a"), for_everyone, "{path}");
        assert!(page.text().contains("Signed in as Sam"));
        let page = Page::open(&owner, path).await;
        assert_eq!(
            page.links("nav a"),
            [&for_everyone[..], &["/people", "/settings"]].concat(),
            "{path}"
        );
    }
    // The first steps do not send a Member to the Owner's settings.
    let new = Page::open(&member, "/").await;
    assert!(
        !new.links("main a")
            .iter()
            .any(|link| link.starts_with("/settings"))
    );
    assert_eq!(new.attributes("nav a[aria-current=page]", "href"), ["/"]);
}
