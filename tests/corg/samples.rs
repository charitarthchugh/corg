//! Checks the Costco sample set in `tests/samples/costco` against itself:
//! every document has an expected result, the results add up, and the
//! documents show what the results record. `README.md` there describes it.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

const DOCUMENT_TYPES: [&str; 3] = ["html", "pdf", "jpg"];

/// One sample: its expected result and the documents that should give it.
struct Sample {
    name: String,
    expected: Value,
    documents: Vec<PathBuf>,
}

impl Sample {
    fn kind(&self) -> &str {
        self.expected["kind"].as_str().unwrap()
    }

    fn lines(&self) -> &[Value] {
        match self.expected.get("lines") {
            Some(lines) => lines.as_array().unwrap(),
            None => &[],
        }
    }

    fn cents(&self, field: &str) -> i64 {
        self.expected[field]
            .as_i64()
            .unwrap_or_else(|| panic!("{} has no {field}", self.name))
    }

    fn documents_of_type(&self, extension: &str) -> impl Iterator<Item = &PathBuf> {
        self.documents
            .iter()
            .filter(move |document| document.extension().unwrap() == extension)
    }

    /// Whether the lines give the printed subtotal and the subtotal gives
    /// the printed total. Cancelled lines are printed but not charged.
    fn adds_up(&self) -> bool {
        let lines: i64 = self
            .lines()
            .iter()
            .filter(|line| line["progress"] != "cancelled")
            .map(|line| cents(line, "price_cents") - cents(line, "discount_cents"))
            .sum();
        let total = lines - self.cents("order_discount_cents")
            + self.cents("shipping_cents")
            + self.cents("fees_cents")
            + self.cents("tax_cents");
        lines == self.cents("subtotal_cents") && total == self.cents("total_cents")
    }
}

fn cents(line: &Value, field: &str) -> i64 {
    line[field]
        .as_i64()
        .unwrap_or_else(|| panic!("a line has no {field}: {line}"))
}

/// Cents as Costco prints them, without the dollar sign: `7009` is `70.09`.
fn printed(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

fn directory() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/samples/costco")
}

fn files_of_type(extension: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(directory())
        .expect("the sample set is in tests/samples/costco")
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|found| found == extension))
        .collect();
    files.sort();
    files
}

fn samples() -> Vec<Sample> {
    files_of_type("json")
        .into_iter()
        .map(|path| {
            let expected = serde_json::from_slice(&fs::read(&path).unwrap())
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let documents = DOCUMENT_TYPES
                .iter()
                .map(|extension| path.with_extension(extension))
                .filter(|document| document.exists())
                .collect();
            Sample {
                name: path.file_stem().unwrap().to_str().unwrap().to_owned(),
                expected,
                documents,
            }
        })
        .collect()
}

/// A page's text as a parser would meet it: entities decoded, not the markup.
fn page_text(page: &Path) -> String {
    let html = scraper::Html::parse_document(&fs::read_to_string(page).unwrap());
    html.root_element().text().collect::<Vec<_>>().join(" ")
}

#[test]
fn every_sample_document_has_an_expected_result() {
    let samples = samples();
    assert!(!samples.is_empty());
    for sample in &samples {
        assert!(
            !sample.documents.is_empty(),
            "{} has no document",
            sample.name
        );
    }
    let described: BTreeSet<&PathBuf> = samples.iter().flat_map(|s| &s.documents).collect();
    for extension in DOCUMENT_TYPES {
        for document in files_of_type(extension) {
            assert!(
                described.contains(&document),
                "{} has no expected result",
                document.display()
            );
        }
    }
}

#[test]
fn the_sample_set_covers_every_kind_of_document_the_ticket_names() {
    let samples = samples();
    let kinds: BTreeSet<&str> = samples.iter().map(Sample::kind).collect();
    for kind in [
        "warehouse_purchase",
        "warehouse_purchase_list",
        "online_order",
        "online_order_list",
        "return",
    ] {
        assert!(kinds.contains(kind), "no sample is a {kind}");
    }
    let progress: BTreeSet<&str> = samples
        .iter()
        .flat_map(Sample::lines)
        .filter_map(|line| line["progress"].as_str())
        .collect();
    assert_eq!(
        progress,
        BTreeSet::from(["cancelled", "delivered", "ordered", "shipped"])
    );
}

#[test]
fn sample_lines_add_up_to_the_printed_total_unless_the_sample_is_deliberately_wrong() {
    let mut deliberately_wrong = 0;
    for sample in samples()
        .iter()
        .filter(|s| s.expected.get("lines").is_some())
    {
        assert!(!sample.lines().is_empty(), "{} has no lines", sample.name);
        let should_add_up = sample.expected["adds_up"].as_bool().unwrap();
        assert_eq!(sample.adds_up(), should_add_up, "{}", sample.name);
        if !should_add_up {
            deliberately_wrong += 1;
        }
    }
    assert!(deliberately_wrong >= 1, "no sample is deliberately wrong");
}

#[test]
fn sample_pages_show_what_their_expected_results_record() {
    for sample in samples() {
        for page in sample.documents_of_type("html") {
            let text = page_text(page);
            let shows = |what: &str| {
                assert!(
                    text.contains(what),
                    "{} does not show {what}",
                    page.display()
                );
            };
            for line in sample.lines() {
                shows(line["item_number"].as_str().unwrap());
                shows(line["name"].as_str().unwrap());
                shows(&printed(cents(line, "price_cents")));
            }
            if sample.expected.get("lines").is_some() {
                shows(&printed(sample.cents("subtotal_cents")));
                shows(&printed(sample.cents("tax_cents")));
                shows(&printed(sample.cents("total_cents")));
            }
            for listed in ["purchases", "orders"] {
                for entry in sample.expected[listed].as_array().into_iter().flatten() {
                    shows(&printed(cents(entry, "total_cents")));
                }
            }
        }
    }
}

/// Catches the identifiers a real page carries. The samples use zeros for a
/// membership number and for the last four digits of a card.
#[test]
fn no_sample_page_carries_a_membership_number_a_card_number_or_a_token() {
    for page in files_of_type("html") {
        let text = page_text(&page);
        for label in ["Member", "Membership Number", "XXXXXXXXXXXXX", "Ending in"] {
            for (at, _) in text.match_indices(label) {
                let digits: String = text[at + label.len()..]
                    .chars()
                    .skip_while(|c| c.is_whitespace())
                    .take_while(char::is_ascii_digit)
                    .collect();
                assert!(
                    digits.chars().all(|digit| digit == '0'),
                    "{} shows {label} {digits}",
                    page.display()
                );
            }
        }
        let html = fs::read_to_string(&page).unwrap().to_lowercase();
        for secret in ["eyj", "bearer", "token", "authorization", "<script"] {
            assert!(
                !html.contains(secret),
                "{} contains {secret}",
                page.display()
            );
        }
    }
}

/// The trial of `pdf-extract` that ticket #3 asks for. It keeps a receipt's
/// columns in order, but it drops and adds spaces and sometimes runs one row
/// into the next, so text is compared here without its spaces.
#[test]
fn pdf_extract_reads_each_line_of_a_sample_pdf_in_order() {
    let mut read = 0;
    for sample in samples() {
        for pdf in sample.documents_of_type("pdf") {
            let text = pdf_extract::extract_text_from_mem(&fs::read(pdf).unwrap()).unwrap();
            let text = squeezed(&text);
            let reads = |what: String| {
                assert!(
                    text.contains(&what),
                    "{} does not read {what}",
                    pdf.display()
                );
            };
            for line in sample.lines() {
                let number = line["item_number"].as_str().unwrap();
                let name = squeezed(line["name"].as_str().unwrap());
                let price = printed(cents(line, "price_cents"));
                if sample.kind() == "online_order" {
                    let unit = printed(cents(line, "unit_price_cents"));
                    let quantity = &line["quantity"];
                    reads(format!(
                        "{name}Item{number}${unit}Quantity{quantity}Total${price}"
                    ));
                } else {
                    reads(format!("{number}{name}{price}"));
                }
            }
            let total = printed(sample.cents("total_cents"));
            if sample.kind() == "online_order" {
                reads(format!("Total${total}"));
            } else {
                reads(format!(
                    "SUBTOTAL{}",
                    printed(sample.cents("subtotal_cents"))
                ));
                reads(format!("Total{total}"));
            }
            read += 1;
        }
    }
    assert!(read >= 6, "only {read} sample PDFs were read");
}

/// Text without its spaces, line breaks and the asterisks Costco puts
/// around some names.
fn squeezed(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '*')
        .collect()
}

#[test]
fn the_note_beside_the_samples_describes_every_document() {
    let note = fs::read_to_string(directory().join("README.md")).unwrap();
    for extension in DOCUMENT_TYPES {
        for document in files_of_type(extension) {
            let name = document.file_name().unwrap().to_str().unwrap();
            assert!(note.contains(name), "the note does not describe {name}");
        }
    }
    assert!(note.contains("## Known gaps"));
}
