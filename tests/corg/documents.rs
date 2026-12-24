use std::fs;

use reqwest::{
    Response,
    multipart::{Form, Part},
};
use serde_json::{Value, json};

use crate::support::{Installation, NAME, Page, Visitor, sample};

/// A PNG of one white pixel.
const PNG: [u8; 69] = [
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xFF, 0xFF, 0x3F,
    0x00, 0x05, 0xFE, 0x02, 0xFE, 0x0D, 0xEF, 0x46, 0xB8, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

/// The documented size limit of a document.
const LIMIT: usize = 20 * 1024 * 1024;

/// Records a Warehouse Purchase and returns its id.
async fn record_purchase(person: &Visitor) -> i64 {
    let membership = person.add_membership("Gold Star").await;
    let response = person
        .post("/api/purchases")
        .json(&json!({
            "purchased_on": "2026-01-15",
            "warehouse": "Seattle",
            "membership_id": membership,
            "lines": [
                { "item_number": "1234567", "name": "Olive Oil 2 L", "quantity": 2, "price_cents": 3398 },
            ],
            "tax_cents": 0,
            "total_cents": 3398,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    response.json::<Value>().await.unwrap()["id"]
        .as_i64()
        .unwrap()
}

/// Sends a file the way a browser's file field does.
async fn attach(person: &Visitor, purchase: i64, name: &str, contents: Vec<u8>) -> Response {
    let file = Part::bytes(contents).file_name(name.to_owned());
    person
        .post(&format!("/api/purchases/{purchase}/documents"))
        .multipart(Form::new().part("file", file))
        .send()
        .await
        .unwrap()
}

/// Attaches a document and returns it as Corg answered.
async fn attached(person: &Visitor, purchase: i64, name: &str, contents: Vec<u8>) -> Value {
    let response = attach(person, purchase, name, contents).await;
    assert_eq!(response.status(), 201);
    response.json().await.unwrap()
}

async fn file(person: &Visitor, document: &Value, which: &str) -> Response {
    person
        .get(&format!("/api/documents/{}/{which}", document["id"]))
        .send()
        .await
        .unwrap()
}

async fn documents(person: &Visitor, purchase: i64) -> Value {
    person
        .get_json(&format!("/api/purchases/{purchase}/documents"))
        .await
}

async fn refusal(response: Response, status: u16) -> String {
    assert_eq!(response.status(), status);
    let body: Value = response.json().await.unwrap();
    body["error"].as_str().unwrap().to_owned()
}

/// How many files the document folder holds.
fn stored_files(installation: &Installation) -> usize {
    match fs::read_dir(installation.data.path().join("documents")) {
        Ok(files) => files.count(),
        Err(_) => 0,
    }
}

/// The contents of each file in the holding folder.
fn held_files(installation: &Installation) -> Vec<Vec<u8>> {
    match fs::read_dir(installation.data.path().join("removed-documents")) {
        Ok(files) => files
            .map(|file| fs::read(file.unwrap().path()).unwrap())
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[tokio::test]
async fn a_pdf_attached_to_a_purchase_can_be_viewed_unchanged() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    let pdf = sample("warehouse_receipt.pdf");

    let document = attached(&owner, purchase, "receipt.pdf", pdf.clone()).await;

    assert_eq!(document["name"], "receipt.pdf");
    assert_eq!(document["media_type"], "application/pdf");
    assert_eq!(document["size_bytes"], pdf.len());
    assert_eq!(document["added_by"], NAME);
    let documents = owner
        .get_json(&format!("/api/purchases/{purchase}/documents"))
        .await;
    assert_eq!(documents, json!([document]));
    let viewed = owner
        .get(&format!("/api/documents/{}/file", document["id"]))
        .send()
        .await
        .unwrap();
    assert_eq!(viewed.status(), 200);
    assert_eq!(viewed.headers()["content-type"], "application/pdf");
    assert_eq!(
        viewed.headers()["content-disposition"],
        "inline; filename=\"receipt.pdf\""
    );
    assert_eq!(viewed.bytes().await.unwrap(), pdf);
}

#[tokio::test]
async fn a_purchase_has_no_documents_until_several_are_attached() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    assert_eq!(documents(&owner, purchase).await, json!([]));
    let photo = sample("warehouse_receipt_photo.jpg");

    let pdf = attached(&owner, purchase, "r.pdf", sample("warehouse_receipt.pdf")).await;
    let jpeg = attached(&owner, purchase, "photo.jpg", photo.clone()).await;
    let png = attached(&owner, purchase, "screenshot.png", PNG.to_vec()).await;

    assert_eq!(jpeg["media_type"], "image/jpeg");
    assert_eq!(png["media_type"], "image/png");
    assert_eq!(documents(&owner, purchase).await, json!([pdf, jpeg, png]));
    assert_eq!(stored_files(&installation), 3);
    let viewed = file(&owner, &jpeg, "file").await;
    assert_eq!(viewed.headers()["content-type"], "image/jpeg");
    assert_eq!(viewed.bytes().await.unwrap(), photo);
    let viewed = file(&owner, &png, "file").await;
    assert_eq!(viewed.headers()["content-type"], "image/png");
    assert_eq!(viewed.bytes().await.unwrap()[..], PNG);
}

#[tokio::test]
async fn a_document_can_be_downloaded_unchanged_under_its_name() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    let photo = sample("warehouse_receipt_photo.jpg");
    let document = attached(
        &owner,
        purchase,
        "C:\\photos\\Reçu \"1\".jpg",
        photo.clone(),
    )
    .await;
    assert_eq!(document["name"], "Reçu \"1\".jpg");

    let downloaded = file(&owner, &document, "download").await;

    assert_eq!(downloaded.status(), 200);
    assert_eq!(downloaded.headers()["content-type"], "image/jpeg");
    assert_eq!(
        downloaded.headers()["content-disposition"],
        "attachment; filename=\"Re_u _1_.jpg\"; filename*=UTF-8''Re%C3%A7u%20%221%22.jpg"
    );
    assert_eq!(downloaded.bytes().await.unwrap(), photo);
}

#[tokio::test]
async fn files_that_are_not_a_pdf_a_jpeg_or_a_png_are_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    let others: [(&str, &[u8]); 5] = [
        ("notes.txt", b"2 x olive oil"),
        ("page.html", b"<!DOCTYPE html><script>alert(1)</script>"),
        (
            "drawing.svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
        ),
        ("animation.gif", b"GIF89a\x01\x00\x01\x00"),
        ("archive.zip", b"PK\x03\x04"),
    ];

    for (name, contents) in others {
        let response = attach(&owner, purchase, name, contents.to_vec()).await;
        let message = refusal(response, 415).await;
        assert!(message.contains("not a PDF, a JPEG or a PNG"), "{message}");
    }

    assert_eq!(documents(&owner, purchase).await, json!([]));
    assert_eq!(stored_files(&installation), 0);
}

#[tokio::test]
async fn the_type_of_a_file_is_checked_from_its_contents_not_its_name() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;

    let page = b"<html><script>alert(1)</script></html>".to_vec();
    let response = attach(&owner, purchase, "receipt.pdf", page).await;
    refusal(response, 415).await;
    let document = attached(&owner, purchase, "receipt.pdf", PNG.to_vec()).await;

    assert_eq!(document["media_type"], "image/png");
    let viewed = file(&owner, &document, "file").await;
    assert_eq!(viewed.headers()["content-type"], "image/png");
}

#[tokio::test]
async fn a_file_over_the_size_limit_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    let mut pdf = sample("warehouse_receipt.pdf");
    pdf.resize(LIMIT, b'\n');
    let mut too_large = pdf.clone();
    too_large.push(b'\n');

    let response = attach(&owner, purchase, "long.pdf", too_large).await;
    let message = refusal(response, 413).await;
    assert!(message.contains("at most 20 MB"), "{message}");
    assert_eq!(documents(&owner, purchase).await, json!([]));

    let document = attached(&owner, purchase, "long.pdf", pdf).await;
    assert_eq!(document["size_bytes"], LIMIT);
}

#[tokio::test]
async fn an_upload_without_a_file_is_refused() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;

    let empty = attach(&owner, purchase, "", Vec::new()).await;
    let message = refusal(empty, 422).await;
    assert_eq!(message, "Select a file to attach.");

    let not_a_form = owner
        .post(&format!("/api/purchases/{purchase}/documents"))
        .body(sample("warehouse_receipt.pdf"))
        .send()
        .await
        .unwrap();
    let message = refusal(not_a_form, 422).await;
    assert!(message.contains("multipart/form-data"), "{message}");
}

#[tokio::test]
async fn a_document_cannot_be_attached_to_a_purchase_that_does_not_exist() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;

    let response = attach(&owner, purchase + 1, "r.png", PNG.to_vec()).await;

    assert_eq!(refusal(response, 404).await, "There is no such purchase.");
    assert_eq!(stored_files(&installation), 0);
    let response = owner
        .get(&format!("/api/purchases/{}/documents", purchase + 1))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = owner.get("/api/documents/1/file").send().await.unwrap();
    assert_eq!(refusal(response, 404).await, "There is no such document.");
}

#[tokio::test]
async fn documents_are_available_to_everyone_in_the_household_and_nobody_else() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    let document = attached(&owner, purchase, "r.png", PNG.to_vec()).await;
    let member = installation.member("Sam").await;

    assert_eq!(documents(&member, purchase).await, json!([document]));
    let viewed = file(&member, &document, "file").await;
    assert_eq!(viewed.bytes().await.unwrap()[..], PNG);
    let by_member = attached(&member, purchase, "m.png", PNG.to_vec()).await;
    assert_eq!(by_member["added_by"], "Sam");

    let visitor = installation.visitor();
    let attempts = [
        attach(&visitor, purchase, "v.png", PNG.to_vec()).await,
        visitor
            .get(&format!("/api/purchases/{purchase}/documents"))
            .send()
            .await
            .unwrap(),
        file(&visitor, &document, "file").await,
        file(&visitor, &document, "download").await,
        visitor
            .delete(&format!("/api/documents/{}", document["id"]))
            .send()
            .await
            .unwrap(),
    ];
    for attempt in attempts {
        assert_eq!(refusal(attempt, 401).await, "Sign in first.");
    }
    assert_eq!(
        documents(&owner, purchase).await,
        json!([document, by_member])
    );

    // A person who has lost access is refused too, and what they attached stays.
    let people = owner.get_json("/api/people").await;
    let sam = people[1]["id"].as_i64().unwrap();
    let removed = owner.delete(&format!("/api/people/{sam}")).send().await;
    assert_eq!(removed.unwrap().status(), 204);
    assert_eq!(file(&member, &document, "file").await.status(), 401);
    let left = documents(&owner, purchase).await;
    assert_eq!(left[1]["name"], "m.png");
    assert_eq!(left[1]["added_by"], Value::Null);
}

#[tokio::test]
async fn a_document_attached_by_mistake_can_be_removed() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    let kept = attached(&owner, purchase, "right.png", PNG.to_vec()).await;
    let mistake = attached(&owner, purchase, "wrong.png", PNG.to_vec()).await;
    let member = installation.member("Sam").await;

    let removed = member
        .delete(&format!("/api/documents/{}", mistake["id"]))
        .send()
        .await
        .unwrap();

    assert_eq!(removed.status(), 204);
    assert_eq!(documents(&owner, purchase).await, json!([kept]));
    assert_eq!(file(&owner, &mistake, "file").await.status(), 404);
    assert_eq!(file(&owner, &mistake, "download").await.status(), 404);
    assert_eq!(file(&owner, &kept, "file").await.status(), 200);
    assert_eq!(stored_files(&installation), 1);
    let again = member
        .delete(&format!("/api/documents/{}", mistake["id"]))
        .send()
        .await
        .unwrap();
    assert_eq!(refusal(again, 404).await, "There is no such document.");
}

#[tokio::test]
async fn a_document_is_sent_so_that_it_cannot_run_scripts_in_corgs_pages() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    // A PNG that would be a page with a script if a browser guessed its type.
    let mut disguised = PNG.to_vec();
    disguised.extend_from_slice(b"<html><script>alert(1)</script></html>");
    let image = attached(&owner, purchase, "page.html", disguised).await;
    let pdf = attached(&owner, purchase, "r.pdf", sample("warehouse_receipt.pdf")).await;

    for which in ["file", "download"] {
        let sent = file(&owner, &image, which).await;
        assert_eq!(sent.headers()["content-type"], "image/png");
        assert_eq!(sent.headers()["x-content-type-options"], "nosniff");
        assert_eq!(
            sent.headers()["content-security-policy"],
            "default-src 'none'; sandbox"
        );
        let sent = file(&owner, &pdf, which).await;
        assert_eq!(sent.headers()["content-type"], "application/pdf");
        assert_eq!(sent.headers()["x-content-type-options"], "nosniff");
    }
}

#[tokio::test]
async fn the_file_of_a_removed_document_moves_to_the_holding_folder() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    let pdf = sample("warehouse_receipt.pdf");
    let kept = attached(&owner, purchase, "right.png", PNG.to_vec()).await;
    let mistake = attached(&owner, purchase, "wrong.pdf", pdf.clone()).await;
    assert_eq!(held_files(&installation), Vec::<Vec<u8>>::new());

    let removed = owner
        .delete(&format!("/api/documents/{}", mistake["id"]))
        .send()
        .await
        .unwrap();

    assert_eq!(removed.status(), 204);
    assert_eq!(documents(&owner, purchase).await, json!([kept]));
    assert_eq!(stored_files(&installation), 1);
    assert!(held_files(&installation) == [pdf]);
}

#[tokio::test]
async fn a_document_whose_file_cannot_be_written_is_not_recorded() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    // A file where the document folder belongs.
    let in_the_way = installation.data.path().join("documents");
    fs::write(&in_the_way, b"").unwrap();

    let refused = attach(&owner, purchase, "r.png", PNG.to_vec()).await;

    assert_eq!(refused.status(), 500);
    assert_eq!(documents(&owner, purchase).await, json!([]));
    fs::remove_file(in_the_way).unwrap();
    // Once the file can be written, only the whole file is in the folder.
    let document = attached(&owner, purchase, "r.png", PNG.to_vec()).await;
    assert_eq!(documents(&owner, purchase).await, json!([document]));
    let folder = installation.data.path().join("documents");
    let files: Vec<_> = fs::read_dir(folder).unwrap().map(Result::unwrap).collect();
    assert_eq!(files.len(), 1);
    assert_eq!(fs::read(files[0].path()).unwrap(), PNG);
    assert_eq!(files[0].file_name().len(), 32);
}

/// What Corg found when it started, as the Owner is told.
async fn check(owner: &Visitor) -> Value {
    owner.get_json("/api/documents/check").await
}

#[tokio::test]
async fn at_startup_corg_reports_where_the_files_and_the_documents_disagree_and_changes_nothing() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    let whole = attached(&owner, purchase, "whole.png", PNG.to_vec()).await;
    let lost = attached(
        &owner,
        purchase,
        "lost.pdf",
        sample("warehouse_receipt.pdf"),
    )
    .await;
    let folder = installation.data.path().join("documents");
    // The file of the PDF goes missing, and a file appears that Corg did not put there.
    let files = fs::read_dir(&folder)
        .unwrap()
        .map(|file| file.unwrap().path());
    let of_pdf: Vec<_> = files
        .filter(|file| fs::metadata(file).unwrap().len() != PNG.len() as u64)
        .collect();
    assert_eq!(of_pdf.len(), 1);
    let stored_as = of_pdf[0].file_name().unwrap().to_str().unwrap().to_owned();
    fs::remove_file(&of_pdf[0]).unwrap();
    fs::write(folder.join("notes.txt"), b"not a document").unwrap();
    // Corg looks when it starts, not before.
    let agree = json!({ "documents_without_file": [], "files_without_document": [] });
    assert_eq!(check(&owner).await, agree);

    let installation = installation.restart().await;

    let owner = installation.owner().await;
    assert_eq!(
        check(&owner).await,
        json!({
            "documents_without_file": [{
                "id": lost["id"],
                "name": "lost.pdf",
                "purchase_id": purchase,
                "stored_as": stored_as,
                "in_trash": false,
            }],
            "files_without_document": ["notes.txt"],
        })
    );
    // Nothing was repaired or removed.
    assert_eq!(documents(&owner, purchase).await, json!([whole, lost]));
    assert_eq!(
        fs::read(folder.join("notes.txt")).unwrap(),
        b"not a document"
    );
    assert_eq!(stored_files(&installation), 2);
    assert!(held_files(&installation).is_empty());
    // Only the Owner is told.
    let member = installation.member("Sam").await;
    let refused = member.get("/api/documents/check").send().await.unwrap();
    assert_eq!(refused.status(), 403);
}

#[tokio::test]
async fn settings_show_the_owner_what_corg_found_at_startup() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;
    let purchase = record_purchase(&owner).await;
    attached(&owner, purchase, "lost.png", PNG.to_vec()).await;
    let settings = Page::open(&owner, "/settings").await;
    assert_eq!(settings.texts("#documents"), [""; 0]);
    let folder = installation.data.path().join("documents");
    let file = fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
    let stored_as = file.file_name().into_string().unwrap();
    fs::remove_file(file.path()).unwrap();
    fs::write(folder.join("notes.txt"), b"not a document").unwrap();

    let installation = installation.restart().await;

    let owner = installation.owner().await;
    let settings = Page::open(&owner, "/settings").await;
    assert_eq!(settings.texts("#documents h2"), ["Documents"]);
    let said = settings.texts("#documents").join(" ");
    assert!(said.contains("Corg changed nothing."), "{said}");
    assert_eq!(
        settings.texts("#documents li"),
        [
            format!("lost.png, a document of a purchase. Its file is {stored_as}."),
            "notes.txt".to_owned(),
        ]
    );
    assert_eq!(
        settings.links("#documents li a"),
        [format!("/purchases/{purchase}")]
    );
}
