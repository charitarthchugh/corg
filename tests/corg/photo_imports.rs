//! Importing a purchase or a return from a photo of its paper receipt. The
//! photo reader is replaced: it finds the text each test gives it.

use std::{fs, time::Duration};

use corg::photo_reader::{Point, TextLine};
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};
use tokio::time::{sleep, timeout};

use crate::support::{Installation, Visitor, text_line, upload};

/// The sample photo of a paper warehouse receipt.
pub fn photo() -> Vec<u8> {
    fs::read("tests/samples/costco/warehouse_receipt_photo.jpg").unwrap()
}

/// What the real photo reader finds on the sample photo, in the order it
/// gives it: the text of each line, and its left, top, right and bottom.
const ON_THE_PHOTO: &[(&str, [f32; 4])] = &[
    ("OSTCO", [298.0, 155.0, 1023.0, 330.0]),
    ("EWHOLESALE", [400.0, 306.0, 993.0, 378.0]),
    ("MR Member", [72.0, 635.0, 328.0, 695.0]),
    (
        "***START OF PRE-SCANNED ITEMS*********",
        [74.0, 757.0, 1117.0, 819.0],
    ),
    ("1346909 KS 0RG 2% 4L", [219.0, 875.0, 770.0, 937.0]),
    ("10.29", [898.0, 880.0, 1041.0, 940.0]),
    ("435259 2% FINE-FILT", [243.0, 935.0, 769.0, 996.0]),
    ("6.69", [920.0, 940.0, 1043.0, 999.0]),
    ("435259 2% FINE-FILT", [246.0, 995.0, 770.0, 1055.0]),
    ("6.69", [922.0, 999.0, 1044.0, 1059.0]),
    ("1944033 CHAMP SHORT", [225.0, 1056.0, 745.0, 1113.0]),
    ("17.99 H", [903.0, 1058.0, 1128.0, 1119.0]),
    ("2030193 TPD/1944033", [225.0, 1116.0, 747.0, 1174.0]),
    ("5.00- H", [923.0, 1113.0, 1130.0, 1180.0]),
    ("295619 KS BAGS 60", [253.0, 1177.0, 721.0, 1233.0]),
    ("12.99 H", [905.0, 1175.0, 1130.0, 1239.0]),
    ("2 @ 9.69", [111.0, 1235.0, 343.0, 1290.0]),
    ("430 XL EGGS", [335.0, 1295.0, 645.0, 1353.0]),
    ("19.38", [907.0, 1293.0, 1050.0, 1358.0]),
    ("*END OF PRE-SCANNED ITEMS", [85.0, 1410.0, 1129.0, 1471.0]),
    (
        "TOTAL NUMBER OF PRE-SCANNED ITEMS= 7",
        [92.0, 1528.0, 1075.0, 1593.0],
    ),
    (
        "TOTAL NUMBER OF ITEMS SOLD = 7",
        [94.0, 1652.0, 947.0, 1715.0],
    ),
    ("SUBTOTAL", [315.0, 1713.0, 541.0, 1765.0]),
    ("69.03", [904.0, 1713.0, 1048.0, 1772.0]),
    ("TAX", [315.0, 1766.0, 411.0, 1825.0]),
    ("3.38", [928.0, 1773.0, 1049.0, 1831.0]),
    ("TOTAL", [307.0, 1826.0, 460.0, 1883.0]),
    ("72.41", [902.0, 1835.0, 1071.0, 1886.0]),
    ("ACCT: MASTERCARD", [102.0, 2002.0, 539.0, 2057.0]),
    ("2026/03/01", [586.0, 2122.0, 850.0, 2175.0]),
    ("AMOUNT:72.41", [93.0, 2530.0, 448.0, 2589.0]),
    ("72.41", [896.0, 2937.0, 1035.0, 3001.0]),
    ("MasterCard", [304.0, 2947.0, 589.0, 3002.0]),
    ("CHANGE", [305.0, 3003.0, 480.0, 3058.0]),
    ("0.00", [919.0, 2996.0, 1040.0, 3057.0]),
    ("TOTAL NUMBER OF ITEMS SOLD", [88.0, 3178.0, 854.0, 3238.0]),
    ("7", [938.0, 3176.0, 991.0, 3235.0]),
    ("TOTAL DISCOUNT(S)", [88.0, 3240.0, 569.0, 3298.0]),
    ("$ 5.00", [806.0, 3236.0, 984.0, 3298.0]),
    ("MR 2026/03/01 09:56", [144.0, 4235.0, 1051.0, 4350.0]),
];

pub fn on_the_photo() -> Vec<TextLine> {
    let lines = ON_THE_PHOTO.iter();
    lines.map(|(text, edges)| text_line(text, *edges)).collect()
}

/// The purchase lines printed on the sample photo, read off it by hand:
/// item number, name as the reader spells it, quantity, price and discount.
const PRINTED_LINES: [(&str, &str, i64, i64, i64); 6] = [
    ("1346909", "KS 0RG 2% 4L", 1, 1029, 0),
    ("435259", "2% FINE-FILT", 1, 669, 0),
    ("435259", "2% FINE-FILT", 1, 669, 0),
    ("1944033", "CHAMP SHORT", 1, 1799, 500),
    ("295619", "KS BAGS 60", 1, 1299, 0),
    ("430", "XL EGGS", 2, 1938, 0),
];

pub fn assert_has_the_printed_lines(purchase: &Value) {
    let lines: Vec<(&str, &str, i64, i64, i64)> = purchase["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            (
                line["product"]["item_number"].as_str().unwrap(),
                line["product"]["name"].as_str().unwrap(),
                line["quantity"].as_i64().unwrap(),
                line["price_cents"].as_i64().unwrap(),
                line["discount_cents"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(lines, PRINTED_LINES);
}

/// Imports a photo that the reader finds `lines` on, and returns what the
/// import says.
async fn import(installation: &Installation, person: &Visitor, lines: Vec<TextLine>) -> Value {
    let membership = person.add_membership("Gold Star").await;
    installation.photo_reader.finds(lines);
    let response = upload(person, membership, "receipt.jpg", photo()).await;
    assert_eq!(response.status(), 201);
    let imported: Value = response.json().await.unwrap();
    assert_eq!(imported["outcome"], "imported");
    imported
}

#[tokio::test]
async fn uploading_a_photo_of_a_receipt_creates_a_purchase_with_the_lines_that_were_read() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let member = installation.member("Sam").await;

    let imported = import(&installation, &member, on_the_photo()).await;

    let purchase = &imported["purchase"];
    assert_eq!(purchase["kind"], "warehouse");
    assert_eq!(purchase["purchased_on"], "2026-03-01");
    assert_eq!(purchase["tax_cents"], 338);
    assert_eq!(purchase["total_cents"], 7241);
    assert_eq!(purchase["membership"]["name"], "Gold Star");
    assert_eq!(purchase["added_by"], "Sam");
    assert_has_the_printed_lines(purchase);
    // The reader was given the photo that was uploaded.
    assert_eq!(installation.photo_reader.photos(), [photo()]);

    let opened = member
        .get_json(&format!("/api/purchases/{}", purchase["id"]))
        .await;
    assert_eq!(&opened, purchase);
}

/// The same text on a receipt photographed at a tilt: every corner turned
/// by `degrees` about the top left of the photo.
fn tilted(lines: Vec<TextLine>, degrees: f32) -> Vec<TextLine> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let turned = |corner: Point| Point {
        x: corner.x * cos - corner.y * sin,
        y: corner.x * sin + corner.y * cos,
    };
    lines
        .into_iter()
        .map(|line| TextLine {
            corners: line.corners.map(turned),
            ..line
        })
        .collect()
}

#[tokio::test]
async fn item_numbers_names_and_prices_are_paired_by_their_positions_on_the_receipt() {
    // The order the reader gives the text in says nothing: here every
    // price comes before every item, and then the other way round.
    let mut prices_first = on_the_photo();
    prices_first.sort_by_key(|line| line.corners[0].x < 800.0);
    let mut backwards = on_the_photo();
    backwards.reverse();
    // At this tilt a price is level with the item of the row above it, so
    // only how each row runs pairs them.
    let tilted_right = tilted(on_the_photo(), 4.0);
    let tilted_left = tilted(on_the_photo(), -4.0);

    for lines in [prices_first, backwards, tilted_right, tilted_left] {
        let installation = Installation::with_owner().await;
        installation.set_up_photo_reading().await;
        let owner = installation.owner().await;

        let imported = import(&installation, &owner, lines).await;

        assert_has_the_printed_lines(&imported["purchase"]);
        assert_eq!(imported["purchase"]["total_cents"], 7241);
        assert_eq!(imported["purchase"]["purchased_on"], "2026-03-01");
    }
}

#[tokio::test]
async fn a_photo_import_needs_review_even_when_it_adds_up() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let nothing_kept = owner.get_json("/api/kept").await;

    // The sample adds up: its lines come to the subtotal of 69.03, and
    // with the tax of 3.38 to the total of 72.41.
    let imported = import(&installation, &owner, on_the_photo()).await;

    let purchase = &imported["purchase"];
    assert_eq!(purchase["needs_review"], true);
    let note = purchase["review_note"].as_str().unwrap();
    assert!(note.contains("read it from a photo"), "{note}");
    assert!(!note.contains("The sum of"), "{note}");
    let needs_review = owner.get_json("/api/needs-review").await;
    assert_eq!(needs_review["purchases"][0]["id"], purchase["id"]);
    // It does not count until a person has approved it.
    assert_eq!(owner.get_json("/api/kept").await, nothing_kept);

    let approve = format!("/api/purchases/{}/approve", purchase["id"]);
    let approved = owner.post(&approve).send().await.unwrap();
    assert_eq!(approved.status(), 200);
    let approved: Value = approved.json().await.unwrap();
    assert_eq!(approved["needs_review"], false);
    assert_ne!(owner.get_json("/api/kept").await, nothing_kept);
}

#[tokio::test]
async fn a_photo_that_does_not_add_up_says_so_as_well() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    // The reader missed the price of the eggs, so that line is not read.
    let mut lines = on_the_photo();
    lines.retain(|line| line.text != "19.38");

    let imported = import(&installation, &owner, lines).await;

    let purchase = &imported["purchase"];
    assert_eq!(purchase["lines"].as_array().unwrap().len(), 5);
    assert_eq!(purchase["needs_review"], true);
    let note = purchase["review_note"].as_str().unwrap();
    assert!(note.contains("read it from a photo"), "{note}");
    assert!(note.contains("shows a subtotal of $69.03"), "{note}");
}

#[tokio::test]
async fn the_photo_is_kept_as_a_document_of_what_was_imported() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let member = installation.member("Sam").await;

    let imported = import(&installation, &member, on_the_photo()).await;

    let purchase = imported["purchase"]["id"].as_i64().unwrap();
    let documents = member
        .get_json(&format!("/api/purchases/{purchase}/documents"))
        .await;
    let documents = documents.as_array().unwrap();
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0]["name"], "receipt.jpg");
    assert_eq!(documents[0]["media_type"], "image/jpeg");
    assert_eq!(documents[0]["added_by"], "Sam");
    let file = member
        .get(&format!("/api/documents/{}/file", documents[0]["id"]))
        .send()
        .await
        .unwrap();
    assert_eq!(file.status(), 200);
    assert_eq!(file.headers()["content-type"], "image/jpeg");
    assert_eq!(file.bytes().await.unwrap(), photo());
}

/// A PNG as far as its first bytes say. The stand-in reader does not open it.
fn png() -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.extend_from_slice(b"a screenshot of a photo");
    png
}

#[tokio::test]
async fn a_png_photo_is_read_too() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    installation.photo_reader.finds(on_the_photo());

    let response = upload(&owner, membership, "receipt.png", png()).await;

    assert_eq!(response.status(), 201);
    let imported: Value = response.json().await.unwrap();
    assert_has_the_printed_lines(&imported["purchase"]);
    let documents = owner
        .get_json(&format!(
            "/api/purchases/{}/documents",
            imported["purchase"]["id"]
        ))
        .await;
    assert_eq!(documents[0]["media_type"], "image/png");
}

#[tokio::test]
async fn a_heic_photo_is_refused_with_how_to_convert_it() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    installation.photo_reader.finds(on_the_photo());
    // How a photo taken by an iPhone starts.
    for brand in ["heic", "heix", "mif1"] {
        let mut heic = b"\0\0\0\x18ftyp".to_vec();
        heic.extend_from_slice(brand.as_bytes());
        heic.extend_from_slice(b"\0\0\0\0mif1heic and then the photo");

        let response = upload(&owner, membership, "IMG_0042.HEIC", heic).await;

        assert_eq!(response.status(), 422, "{brand}");
        let body: Value = response.json().await.unwrap();
        let message = body["error"].as_str().unwrap();
        assert!(message.contains("HEIC"), "{message}");
        assert!(message.contains("Convert it to a JPEG"), "{message}");
    }
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));
    assert!(installation.photo_reader.photos().is_empty());
}

/// What the reader would find on the paper receipt of a return. No real one
/// was available: this is a purchase receipt with a minus after every amount.
fn on_a_return_receipt() -> Vec<TextLine> {
    vec![
        text_line("SYNTHVILLE #999", [300.0, 100.0, 800.0, 160.0]),
        text_line("REFUND", [400.0, 200.0, 640.0, 260.0]),
        text_line("9000103 KS ALMOND MLK", [200.0, 300.0, 760.0, 360.0]),
        text_line("6.99-", [900.0, 302.0, 1060.0, 362.0]),
        text_line("2 @ 11.99-", [110.0, 362.0, 380.0, 420.0]),
        text_line("9000105 KS BATH TISSUE", [200.0, 422.0, 770.0, 482.0]),
        text_line("23.98- A", [900.0, 424.0, 1120.0, 484.0]),
        text_line("SUBTOTAL", [300.0, 600.0, 540.0, 660.0]),
        text_line("30.97-", [900.0, 601.0, 1060.0, 661.0]),
        text_line("TAX", [300.0, 662.0, 400.0, 722.0]),
        text_line("2.40-", [900.0, 663.0, 1060.0, 723.0]),
        text_line("**** TOTAL", [200.0, 724.0, 460.0, 784.0]),
        text_line("33.37-", [900.0, 725.0, 1060.0, 785.0]),
        text_line("21099900500322611081010", [200.0, 1000.0, 900.0, 1060.0]),
        text_line("11/08/2026 10:10 999 5 322", [100.0, 1100.0, 900.0, 1160.0]),
    ]
}

#[tokio::test]
async fn a_photo_of_a_return_receipt_creates_a_return_that_needs_review() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let member = installation.member("Sam").await;

    let imported = import(&installation, &member, on_a_return_receipt()).await;

    let a_return = &imported["return"];
    assert_eq!(a_return["returned_on"], "2026-11-08");
    assert_eq!(a_return["refund_total_cents"], 3337);
    assert_eq!(a_return["receipt_number"], "21099900500322611081010");
    let lines: Vec<(&str, i64, i64)> = a_return["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|line| {
            (
                line["product"]["item_number"].as_str().unwrap(),
                line["quantity"].as_i64().unwrap(),
                line["refund_cents"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(lines, [("9000103", 1, 699), ("9000105", 2, 2398)]);
    assert_eq!(a_return["needs_review"], true);
    let note = a_return["review_note"].as_str().unwrap();
    assert!(note.contains("read it from a photo"), "{note}");
    let needs_review = member.get_json("/api/needs-review").await;
    assert_eq!(needs_review["returns"][0]["id"], a_return["id"]);
    let documents = member
        .get_json(&format!("/api/returns/{}/documents", a_return["id"]))
        .await;
    assert_eq!(documents[0]["media_type"], "image/jpeg");
}

#[tokio::test]
async fn a_photo_showing_the_number_under_the_barcode_is_recognised_when_imported_again() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let mut lines = on_the_photo();
    lines.push(text_line(
        "2109 9900 5003 2261 1071 432",
        [150.0, 4000.0, 1000.0, 4060.0],
    ));
    let imported = import(&installation, &owner, lines).await;
    let purchase = &imported["purchase"];
    assert_eq!(purchase["receipt_number"], "21099900500322611071432");
    let membership = purchase["membership"]["id"].as_i64().unwrap();

    let again = upload(&owner, membership, "again.jpg", photo()).await;

    assert_eq!(again.status(), 200);
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "already_imported");
    assert_eq!(again["purchase"]["id"], purchase["id"]);
    let purchases = owner.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_photo_without_a_receipt_on_it_says_so_and_records_nothing() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let membership = owner.add_membership("Gold Star").await;
    installation.photo_reader.finds(vec![
        text_line("HAPPY BIRTHDAY", [100.0, 100.0, 800.0, 200.0]),
        text_line("ROBIN", [300.0, 300.0, 600.0, 400.0]),
    ]);

    let response = upload(&owner, membership, "cake.jpg", photo()).await;

    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.unwrap();
    let message = body["error"].as_str().unwrap();
    assert!(
        message.contains("did not find a warehouse receipt"),
        "{message}"
    );
    assert_eq!(body["enter_by_hand"], "/purchases/new");
    assert_eq!(owner.get_json("/api/purchases").await, json!([]));
    assert!(!installation.data.path().join("documents").exists());
}

#[tokio::test]
async fn without_the_models_a_photo_is_not_read_but_can_be_attached_to_a_purchase_entered_by_hand()
{
    let installation = Installation::with_owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;
    installation.photo_reader.finds(on_the_photo());

    let response = upload(&member, membership, "receipt.jpg", photo()).await;

    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.unwrap();
    let message = body["error"].as_str().unwrap();
    assert!(
        message.contains("the photo-reading models are not installed"),
        "{message}"
    );
    assert!(message.contains("The Owner can download"), "{message}");
    assert!(
        message.contains("attach a photo as a document"),
        "{message}"
    );
    assert_eq!(body["enter_by_hand"], "/purchases/new");
    assert!(installation.photo_reader.photos().is_empty());
    assert_eq!(member.get_json("/api/purchases").await, json!([]));

    let by_hand = member
        .post("/api/purchases")
        .json(&json!({
            "purchased_on": "2026-03-01",
            "warehouse": "Synthville",
            "membership_id": membership,
            "lines": [
                { "item_number": "430", "name": "XL EGGS", "quantity": 2, "price_cents": 1938 },
            ],
            "tax_cents": 0,
            "total_cents": 1938,
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(by_hand.status(), 201);
    let by_hand: Value = by_hand.json().await.unwrap();
    let file = Part::bytes(photo()).file_name("receipt.jpg");
    let attached = member
        .post(&format!("/api/purchases/{}/documents", by_hand["id"]))
        .multipart(Form::new().part("file", file))
        .send()
        .await
        .unwrap();
    assert_eq!(attached.status(), 201);
    let attached: Value = attached.json().await.unwrap();
    assert_eq!(attached["media_type"], "image/jpeg");
}

#[tokio::test]
async fn reading_a_photo_does_not_hold_up_other_people() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let member = installation.member("Sam").await;
    let membership = member.add_membership("Gold Star").await;
    installation.photo_reader.finds(on_the_photo());
    installation.photo_reader.hold();

    let importing = tokio::spawn(async move {
        let response = upload(&member, membership, "receipt.jpg", photo()).await;
        response.status()
    });
    let reading = timeout(Duration::from_secs(10), async {
        while installation.photo_reader.photos().is_empty() {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    // While the photo is being read, someone else is answered.
    let answered = timeout(Duration::from_secs(10), owner.get("/api/purchases").send()).await;
    let still_reading = !importing.is_finished();
    installation.photo_reader.release();

    reading.expect("the photo was never given to the reader");
    let answered = answered.expect("nobody else was answered while a photo was read");
    assert_eq!(answered.unwrap().status(), 200);
    assert!(still_reading);
    assert_eq!(importing.await.unwrap(), 201);
    let purchases = owner.get_json("/api/purchases").await;
    assert_eq!(purchases.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn reading_a_photo_downloads_nothing_and_sends_nothing_to_the_model_source() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let asked_for = installation.model_source.requests();

    import(&installation, &owner, on_the_photo()).await;

    assert_eq!(installation.model_source.requests(), asked_for);
}

/// What the photo reader finds on the receipt of a fuel station. The layout
/// and the reader's mistakes ("11" for the number sign, a space after the
/// dollar sign) are those of a real receipt. The numbers are made up.
const ON_A_FUEL_RECEIPT: &[(&str, [f32; 4])] = &[
    ("VVTO.ESALE", [342.0, 105.0, 690.0, 149.0]),
    ("Costco 11999", [268.0, 210.0, 540.0, 248.0]),
    ("1 Example Way", [293.0, 257.0, 596.0, 297.0]),
    ("Synthville, HJ 00000", [239.0, 306.0, 618.0, 349.0]),
    ("Hember#", [132.0, 512.0, 319.0, 552.0]),
    ("Invoice#", [133.0, 564.0, 344.0, 605.0]),
    ("12345", [591.0, 567.0, 724.0, 607.0]),
    ("Date:", [128.0, 617.0, 259.0, 659.0]),
    ("11/07/26", [519.0, 620.0, 728.0, 659.0]),
    ("Time:", [128.0, 667.0, 260.0, 712.0]),
    ("09:13", [596.0, 671.0, 728.0, 713.0]),
    ("Auth#", [126.0, 723.0, 264.0, 765.0]),
    ("00000D", [565.0, 723.0, 728.0, 765.0]),
    ("Pump", [111.0, 1004.0, 230.0, 1055.0]),
    ("Gallons", [276.0, 1006.0, 469.0, 1049.0]),
    ("Price", [571.0, 1002.0, 710.0, 1050.0]),
    ("5", [109.0, 1060.0, 147.0, 1104.0]),
    ("12.000", [305.0, 1063.0, 473.0, 1107.0]),
    ("$ 3.499", [570.0, 1060.0, 765.0, 1111.0]),
    ("Product", [110.0, 1178.0, 304.0, 1221.0]),
    ("Amount", [546.0, 1177.0, 710.0, 1221.0]),
    ("Regular", [107.0, 1235.0, 306.0, 1288.0]),
    ("$ 41.99", [544.0, 1229.0, 740.0, 1286.0]),
    ("Total Sale", [110.0, 1353.0, 385.0, 1397.0]),
    ("$41.99", [545.0, 1348.0, 742.0, 1404.0]),
];

#[tokio::test]
async fn a_photo_of_a_fuel_receipt_creates_a_purchase_of_one_service() {
    let installation = Installation::with_owner().await;
    installation.set_up_photo_reading().await;
    let owner = installation.owner().await;
    let lines = ON_A_FUEL_RECEIPT.iter();
    let lines: Vec<TextLine> = lines.map(|(text, edges)| text_line(text, *edges)).collect();

    let imported = import(&installation, &owner, lines.clone()).await;

    let purchase = &imported["purchase"];
    assert_eq!(purchase["kind"], "warehouse");
    assert_eq!(purchase["purchased_on"], "2026-11-07");
    assert_eq!(purchase["warehouse"], "Costco #999");
    assert_eq!(purchase["tax_cents"], 0);
    assert_eq!(purchase["total_cents"], 4199);
    let fuel = &purchase["lines"];
    assert_eq!(fuel.as_array().unwrap().len(), 1, "{fuel}");
    assert_eq!(fuel[0]["product"]["item_number"], "FUEL-REGULAR");
    assert_eq!(fuel[0]["product"]["name"], "Regular Fuel");
    assert_eq!(fuel[0]["product"]["is_service"], true);
    assert_eq!(fuel[0]["quantity"], 1);
    assert_eq!(fuel[0]["price_cents"], 4199);
    // It was read from a photo, but it has a number to know it again by.
    let note = purchase["review_note"].as_str().unwrap_or_default();
    assert!(!note.contains("barcode"), "{note}");

    // The same receipt is not recorded twice.
    let membership = purchase["membership"]["id"].as_i64().unwrap();
    installation.photo_reader.finds(lines);
    let again = upload(&owner, membership, "receipt.jpg", photo()).await;
    let again: Value = again.json().await.unwrap();
    assert_eq!(again["outcome"], "already_imported", "{again}");
}
