//! A smoke test of importing a Warehouse Purchase and reviewing it in the
//! pages. The rules behind them are tested through the API.

use reqwest::{
    Response,
    multipart::{Form, Part},
};
use scraper::{Html, Selector};

use crate::support::{Installation, Visitor, text_line};

fn sample(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/samples/costco/{name}")).unwrap()
}

/// What a person sees in their browser.
struct Page {
    status: u16,
    path: String,
    html: Html,
}

impl Page {
    async fn open(visitor: &Visitor, path: &str) -> Self {
        Self::read(visitor.get(path).send().await.unwrap()).await
    }

    /// Chooses a file in the page's import form and sends the form.
    async fn import(&self, visitor: &Visitor, name: &str, file: Vec<u8>) -> Self {
        let form = "form[method=post][action='/import'][enctype='multipart/form-data']";
        assert_eq!(
            self.attributes(&format!("{form} input[type=file]"), "name"),
            ["file"]
        );
        let membership = self.attributes(
            &format!("{form} select[name=membership_id] option"),
            "value",
        );
        let file = Part::bytes(file).file_name(name.to_owned());
        let form = Form::new()
            .text("membership_id", membership[0].clone())
            .part("file", file);
        Self::read(
            visitor
                .post("/import")
                .multipart(form)
                .send()
                .await
                .unwrap(),
        )
        .await
    }

    /// Presses the button of the page's form that goes to `action`.
    async fn press(&self, visitor: &Visitor, action: &str) -> Self {
        let form = format!("form[method=post][action='{action}'] button");
        assert_eq!(self.texts(&form).len(), 1, "no form to {action}");
        Self::read(visitor.post(action).send().await.unwrap()).await
    }

    async fn read(response: Response) -> Self {
        Self {
            status: response.status().as_u16(),
            path: response.url().path().to_owned(),
            html: Html::parse_document(&response.text().await.unwrap()),
        }
    }

    fn text(&self) -> String {
        let text: String = self.html.root_element().text().collect();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The text of each element that `selector` finds, with single spaces.
    fn texts(&self, selector: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found
            .map(|element| {
                let text: String = element.text().collect();
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .collect()
    }

    fn attributes(&self, selector: &str, name: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found
            .map(|element| element.attr(name).unwrap_or_default().to_owned())
            .collect()
    }
}

#[tokio::test]
async fn a_receipt_can_be_imported_reviewed_and_approved() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    owner.add_membership("Gold Star").await;

    // The way to the import page and to the list is on every page.
    let purchases = Page::open(&owner, "/purchases").await;
    let links = purchases.attributes("a", "href");
    assert!(links.contains(&"/import".to_owned()));
    assert!(links.contains(&"/needs-review".to_owned()));
    let list = Page::open(&owner, "/needs-review").await;
    assert_eq!(list.status, 200);
    assert!(list.text().contains("Nothing Needs Review"));

    let page = Page::open(&owner, "/import").await;
    assert_eq!(page.status, 200);
    assert_eq!(
        page.texts("select[name=membership_id] option"),
        ["Gold Star"]
    );

    // A file Corg cannot read stays on the page, with the way to enter it by hand.
    let refused = page
        .import(&owner, "notes.txt", b"eggs and bananas".to_vec())
        .await;
    assert_eq!((refused.status, refused.path.as_str()), (422, "/import"));
    assert_eq!(
        refused.texts("[role=alert]"),
        [
            "This file is not a PDF, a saved Costco page, or a JPEG or PNG photo of a receipt. You can enter it by hand instead."
        ]
    );
    assert_eq!(
        refused.attributes("[role=alert] + p a", "href"),
        ["/purchases/new"]
    );

    // A receipt that does not add up opens as a purchase that Needs Review.
    let name = "warehouse_receipt_wrong_total.pdf";
    let purchase = refused.import(&owner, name, sample(name)).await;
    assert_eq!(purchase.status, 200);
    assert!(purchase.path.starts_with("/purchases/"));
    let approve = format!("{}/approve", purchase.path);
    let review = purchase.texts(".review").join(" ");
    assert!(review.contains("Needs Review"), "{review}");
    assert!(review.contains("prints a subtotal of $48.47"), "{review}");
    assert!(review.contains("does not count"), "{review}");
    assert_eq!(purchase.texts(".documents li a:first-child"), [name]);
    assert_eq!(purchase.texts("tbody tr").len(), 3);

    let list = Page::open(&owner, "/needs-review").await;
    assert_eq!(list.attributes("tbody a", "href"), [purchase.path.as_str()]);
    assert!(list.text().contains("SYNTHVILLE #999"));
    assert!(list.text().contains("prints a subtotal of $48.47"));
    let purchases = Page::open(&owner, "/purchases").await;
    assert!(purchases.texts("tbody tr")[0].contains("Needs Review"));
    let kept = Page::open(&owner, "/kept").await;
    assert!(kept.text().contains("Nothing is Kept yet."));

    // Importing it again opens the same purchase.
    let again = page.import(&owner, name, sample(name)).await;
    assert_eq!((again.status, &again.path), (200, &purchase.path));
    assert_eq!(again.texts(".documents li").len(), 1);

    let approved = purchase.press(&owner, &approve).await;
    assert_eq!((approved.status, &approved.path), (200, &purchase.path));
    assert!(approved.texts(".review").is_empty());
    assert!(!approved.texts("main")[0].contains("Needs Review"));
    let list = Page::open(&owner, "/needs-review").await;
    assert!(list.text().contains("Nothing Needs Review"));
    let kept = Page::open(&owner, "/kept").await;
    assert!(kept.text().contains("KS OLIVE OIL"));
}

#[tokio::test]
async fn a_return_receipt_can_be_imported_reviewed_and_approved() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    owner.add_membership("Gold Star").await;
    let page = Page::open(&owner, "/import").await;

    // The receipt of a return opens as a return whose lines are Unmatched.
    let name = "warehouse_return_receipt.pdf";
    let a_return = page.import(&owner, name, sample(name)).await;
    assert_eq!(a_return.status, 200);
    assert!(a_return.path.starts_with("/returns/"));
    assert!(a_return.texts(".review").is_empty());
    assert_eq!(a_return.texts(".documents li a:first-child"), [name]);
    let lines = a_return.texts("tbody tr");
    assert_eq!(lines.len(), 2);
    assert!(lines.iter().all(|line| line.contains("Unmatched")));
    assert!(a_return.text().contains("$33.20"));
    let again = page.import(&owner, name, sample(name)).await;
    assert_eq!((again.status, &again.path), (200, &a_return.path));

    // One that does not add up Needs Review until someone approves it.
    let wrong = String::from_utf8(sample("warehouse_return_receipt.html")).unwrap();
    let wrong = wrong
        .replace("21099920500072611141102", "21099920500072611141103")
        .replace("<span>33.20-</span>", "<span>35.20-</span>");
    let a_return = page.import(&owner, "wrong.html", wrong.into_bytes()).await;
    assert_eq!(a_return.status, 200);
    assert!(a_return.path.starts_with("/returns/"));
    let approve = format!("{}/approve", a_return.path);
    let review = a_return.texts(".review").join(" ");
    assert!(review.contains("Needs Review"), "{review}");
    assert!(review.contains("prints a total of $35.20"), "{review}");
    let list = Page::open(&owner, "/needs-review").await;
    assert_eq!(list.attributes("tbody a", "href"), [a_return.path.as_str()]);
    assert!(list.text().contains("prints a total of $35.20"));
    let returns = Page::open(&owner, "/returns").await;
    assert!(returns.texts("tbody tr")[0].contains("Needs Review"));

    let approved = a_return.press(&owner, &approve).await;
    assert_eq!((approved.status, &approved.path), (200, &a_return.path));
    assert!(approved.texts(".review").is_empty());
    let list = Page::open(&owner, "/needs-review").await;
    assert!(list.text().contains("Nothing Needs Review"));
}

#[tokio::test]
async fn a_saved_page_kept_as_a_document_opens_as_text() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    owner.add_membership("Gold Star").await;
    let page = Page::open(&owner, "/import").await;

    let name = "warehouse_receipt.html";
    let purchase = page.import(&owner, name, sample(name)).await;
    assert_eq!(purchase.status, 200);
    assert!(purchase.texts(".review").is_empty());
    assert!(purchase.texts(".documents li span")[0].starts_with("Saved page, "));

    let link = purchase.attributes(".documents a", "href")[0].clone();
    let file = owner.get(&link).send().await.unwrap();
    assert_eq!(file.headers()["content-type"], "text/plain; charset=utf-8");
}

#[tokio::test]
async fn an_online_order_can_be_imported_and_imported_again_to_update_its_progress() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    owner.add_membership("Gold Star").await;
    let page = Page::open(&owner, "/import").await;
    assert!(page.text().contains("Online Order"));

    let name = "online_order_in_progress.html";
    let order = page.import(&owner, name, sample(name)).await;
    assert_eq!(order.status, 200);
    assert!(order.path.starts_with("/purchases/"));
    assert_eq!(order.texts("h1"), ["Online Order"]);
    assert!(order.text().contains("1000000003"));
    let rows = order.texts("tbody tr");
    assert_eq!(rows.len(), 4);
    assert!(rows[1].contains("2 Shipped"), "{}", rows[1]);
    assert!(rows[3].contains("1 Cancelled"), "{}", rows[3]);
    assert_eq!(order.texts(".documents li a:first-child"), [name]);

    // The same page again changes nothing and opens the order.
    let again = page.import(&owner, name, sample(name)).await;
    assert_eq!((again.status, &again.path), (200, &order.path));

    // Some days later the water bottles have been delivered.
    let later = String::from_utf8(sample(name)).unwrap().replacen(
        "<li>3 of 3 Delivered</li>",
        "<li>3 of 3 Delivered November 14 completed</li>",
        1,
    );
    let told = page.import(&owner, "later.html", later.into_bytes()).await;
    assert_eq!((told.status, told.path.as_str()), (200, "/import"));
    assert!(told.texts("h1")[0].contains("1000000003"));
    let changed = told.texts(".changed li");
    assert_eq!(changed.len(), 1);
    assert!(changed[0].contains("was 2 Shipped and is now 2 Delivered"));
    assert!(told.texts(".left-alone li").is_empty());
    assert_eq!(told.attributes("main a", "href"), [order.path.as_str()]);
    let order = Page::open(&owner, &order.path).await;
    assert!(order.texts("tbody tr")[1].contains("2 Delivered"));
    assert_eq!(order.texts(".documents li").len(), 2);

    // The first page again is behind, and says what it left as it was.
    let told = page.import(&owner, name, sample(name)).await;
    assert_eq!((told.status, told.path.as_str()), (200, "/import"));
    assert!(told.texts(".changed li").is_empty());
    let left_alone = told.texts(".left-alone li");
    assert_eq!(left_alone.len(), 1);
    assert!(left_alone[0].contains("stays 2 Delivered: the document says Shipped"));
}

#[tokio::test]
async fn a_photo_of_a_receipt_is_imported_and_shown_beside_its_lines_for_review() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    owner.add_membership("Gold Star").await;
    let photo = sample("warehouse_receipt_photo.jpg");

    // Until the Owner has downloaded the models, the page says that photos
    // are not read, and a photo stays on it.
    let page = Page::open(&owner, "/import").await;
    assert!(page.text().contains("Photo reading is not set up"));
    let refused = page.import(&owner, "receipt.jpg", photo.clone()).await;
    assert_eq!((refused.status, refused.path.as_str()), (422, "/import"));
    let alert = refused.texts("[role=alert]").join(" ");
    assert!(alert.contains("Photo reading is not set up"), "{alert}");
    assert_eq!(
        refused.attributes("[role=alert] + p a", "href"),
        ["/purchases/new"]
    );

    installation.set_up_photo_reading().await;
    installation.photo_reader.finds(vec![
        text_line("9000101 KS ORG EGGS", [200.0, 100.0, 700.0, 160.0]),
        text_line("9.49", [900.0, 102.0, 1040.0, 160.0]),
        text_line("SUBTOTAL", [300.0, 200.0, 540.0, 260.0]),
        text_line("9.49", [900.0, 201.0, 1040.0, 260.0]),
        text_line("TAX", [300.0, 300.0, 400.0, 360.0]),
        text_line("0.00", [900.0, 300.0, 1040.0, 360.0]),
        text_line("TOTAL", [300.0, 400.0, 460.0, 460.0]),
        text_line("9.49", [900.0, 400.0, 1040.0, 460.0]),
        text_line("11/07/2026 14:32", [100.0, 600.0, 700.0, 660.0]),
    ]);
    let page = Page::open(&owner, "/import").await;
    assert!(!page.text().contains("Photo reading is not set up"));
    let accepted = page.attributes("form[action='/import'] input[type=file]", "accept");
    assert!(accepted[0].contains("image/jpeg") && accepted[0].contains("image/png"));

    // The photo opens as a purchase that Needs Review, with the photo
    // beside its purchase lines.
    let purchase = page.import(&owner, "receipt.jpg", photo).await;
    assert_eq!(purchase.status, 200);
    assert!(purchase.path.starts_with("/purchases/"));
    let review = purchase.texts(".review").join(" ");
    assert!(review.contains("Needs Review"), "{review}");
    assert!(review.contains("read from a photo"), "{review}");
    assert_eq!(purchase.texts(".beside tbody tr").len(), 1);
    assert!(purchase.texts(".beside tbody tr")[0].contains("KS ORG EGGS"));
    let shown = purchase.attributes(".beside img", "src");
    let documents = purchase.attributes(".documents li a:first-child", "href");
    assert_eq!(shown, documents);
    assert_eq!(
        purchase.texts(".documents li a:first-child"),
        ["receipt.jpg"]
    );
    let file = owner.get(&shown[0]).send().await.unwrap();
    assert_eq!(file.headers()["content-type"], "image/jpeg");

    // Once approved, the photo is one of its documents like any other.
    let approve = format!("{}/approve", purchase.path);
    let approved = purchase.press(&owner, &approve).await;
    assert!(approved.texts(".review").is_empty());
    assert!(approved.attributes(".beside img", "src").is_empty());
    assert_eq!(approved.texts(".documents li").len(), 1);
}
