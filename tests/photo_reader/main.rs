//! Runs the real photo-reading models on the sample photo, through the
//! `corg read-photo` command. These tests need the models, so they are
//! ignored by a plain `cargo test`:
//!
//! ```sh
//! scripts/download-photo-models.sh photo-models
//! CORG_PHOTO_MODELS=photo-models cargo test --test photo_reader -- --ignored
//! ```

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use image::codecs::jpeg::JpegEncoder;
use serde_json::Value;

/// One line of text as the command prints it.
#[derive(Debug)]
struct TextLine {
    /// Top left, top right, bottom right, bottom left, in pixels.
    corners: [(f32, f32); 4],
    confidence: f32,
    text: String,
}

impl TextLine {
    fn top(&self) -> f32 {
        self.corners.iter().map(|c| c.1).fold(f32::MAX, f32::min)
    }

    fn bottom(&self) -> f32 {
        self.corners.iter().map(|c| c.1).fold(f32::MIN, f32::max)
    }

    fn left(&self) -> f32 {
        self.corners.iter().map(|c| c.0).fold(f32::MAX, f32::min)
    }

    fn middle(&self) -> f32 {
        (self.top() + self.bottom()) / 2.0
    }

    /// Whether the other line is printed on this line's row, to its right.
    fn has_to_its_right(&self, other: &TextLine) -> bool {
        (self.top()..=self.bottom()).contains(&other.middle()) && other.left() > self.left()
    }

    fn has_word(&self, word: &str) -> bool {
        self.text.split_whitespace().any(|found| found == word)
    }
}

fn sample(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/samples/costco")
        .join(name)
}

fn models() -> PathBuf {
    let models = env::var("CORG_PHOTO_MODELS")
        .expect("set CORG_PHOTO_MODELS to the folder scripts/download-photo-models.sh filled");
    // The command runs in another folder, so a relative path would be lost.
    fs::canonicalize(models).expect("CORG_PHOTO_MODELS is a folder")
}

fn read_photo(photo: &Path) -> Vec<TextLine> {
    let output = command(photo, &models());
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| {
            let fields: Vec<&str> = line.splitn(3, '\t').collect();
            let [position, confidence, text] = fields[..] else {
                panic!("not position, confidence and text: {line:?}");
            };
            let corners: Vec<(f32, f32)> = position
                .split(' ')
                .map(|corner| {
                    let (x, y) = corner.split_once(',').unwrap();
                    (x.parse().unwrap(), y.parse().unwrap())
                })
                .collect();
            TextLine {
                corners: corners.try_into().expect("four corners"),
                confidence: confidence.parse().unwrap(),
                text: text.to_owned(),
            }
        })
        .collect()
}

fn command(photo: &Path, models: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_corg"))
        .arg("read-photo")
        .arg(photo)
        .env("CORG_PHOTO_MODELS", models)
        .output()
        .unwrap()
}

/// The sample photo as a phone held sideways saves it: the picture lies on
/// its side, and the EXIF data says which way to turn it.
fn sideways_photo(folder: &Path) -> PathBuf {
    let upright = image::open(sample("warehouse_receipt_photo.jpg")).unwrap();
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 95)
        .encode_image(&upright.rotate90())
        .unwrap();
    // One EXIF entry: orientation (0x0112) is 8, "turn a quarter anticlockwise".
    let exif = b"Exif\0\0MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x08\0\0\0\0\0\0";
    let mut photo = jpeg[..2].to_vec();
    photo.extend([0xff, 0xe1]);
    photo.extend((exif.len() as u16 + 2).to_be_bytes());
    photo.extend(exif);
    photo.extend(&jpeg[2..]);
    let path = folder.join("sideways.jpg");
    fs::write(&path, photo).unwrap();
    path
}

/// Cents as Costco prints them, without the dollar sign: 7009 is 70.09.
fn printed(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

/// Checks what was read against the sample's expected result: every purchase
/// line's item number with its price on the same row, and the total.
fn assert_reads_the_receipt(read: &[TextLine]) {
    let expected: Value =
        serde_json::from_slice(&fs::read(sample("warehouse_receipt_photo.json")).unwrap()).unwrap();
    let all = || {
        read.iter()
            .map(|line| format!("{line:?}"))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let mut used = Vec::new();
    for line in expected["lines"].as_array().unwrap() {
        let item_number = line["item_number"].as_str().unwrap();
        let price = printed(line["price_cents"].as_i64().unwrap());
        let found = read.iter().enumerate().position(|(index, item)| {
            !used.contains(&index)
                && item.has_word(item_number)
                && read
                    .iter()
                    .any(|other| item.has_to_its_right(other) && other.text.contains(&price))
        });
        match found {
            Some(index) => used.push(index),
            None => panic!("item {item_number} at {price} was not read:\n{}", all()),
        }
    }

    let total = printed(expected["total_cents"].as_i64().unwrap());
    assert!(
        read.iter().any(|label| label.has_word("TOTAL")
            && read
                .iter()
                .any(|other| label.has_to_its_right(other) && other.text.contains(&total))),
        "the total {total} was not read:\n{}",
        all()
    );

    for line in read {
        assert!(
            (0.0..=1.0).contains(&line.confidence),
            "confidence is between 0 and 1: {line:?}"
        );
    }
}

#[test]
#[ignore = "needs the photo-reading models"]
fn reads_item_numbers_prices_and_the_total_with_their_positions() {
    assert_reads_the_receipt(&read_photo(&sample("warehouse_receipt_photo.jpg")));
}

#[test]
#[ignore = "needs the photo-reading models"]
fn reads_a_photo_turned_sideways_the_right_way_up() {
    let folder = tempfile::tempdir().unwrap();
    assert_reads_the_receipt(&read_photo(&sideways_photo(folder.path())));
}

#[test]
fn says_when_the_installation_has_no_models() {
    let data = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_corg"))
        .arg("read-photo")
        .arg(sample("warehouse_receipt_photo.jpg"))
        .env("CORG_DATA_DIR", data.path())
        .env_remove("CORG_PHOTO_MODELS")
        .output()
        .unwrap();
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(
        message.contains("the photo-reading models are not installed"),
        "{message}"
    );
}
