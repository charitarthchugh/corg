use askama::Template;
use axum::{
    Form, Router,
    extract::{
        Path, State,
        multipart::{Multipart, MultipartRejection},
    },
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};

use super::{
    Shell, SignedIn, WebError, page,
    purchases::{
        DocumentRow, EMPTY_LINES, Fields, MembershipChoice, bought, document_rows, review_photo,
    },
};
use crate::{
    app::{
        Corg, Error,
        documents::MAX_DOCUMENT_MEGABYTES,
        purchases::{QUANTITY_WHEN_LEFT_OUT, not_a_membership},
        returns::{ChosenPurchaseLine, Return, ReturnDetails, ReturnLineDetails},
    },
    http::{AppState, documents},
    money,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/returns", get(returns_page).post(record_return))
        .route("/returns/new", get(new_return_page))
        .route("/returns/unmatched", get(unmatched_page))
        .route("/returns/{id}", get(return_page).post(correct_return))
        .route("/returns/{id}/edit", get(correct_return_page))
        .route("/returns/{id}/lines/{line_id}/match", post(confirm_match))
        .route("/returns/{id}/lines/{line_id}/undo-match", post(undo_match))
        .route(
            "/returns/{id}/documents",
            post(attach_document).layer(documents::body_limit()),
        )
}

#[derive(Template)]
#[template(path = "returns.html")]
struct ReturnsPage {
    shell: Shell,
    returns: Vec<ReturnRow>,
}

struct ReturnRow {
    id: i32,
    returned_on: String,
    membership: String,
    refund_total: String,
    needs_review: bool,
}

#[derive(Template)]
#[template(path = "unmatched_return_lines.html")]
struct UnmatchedPage {
    shell: Shell,
    lines: Vec<UnmatchedRow>,
}

struct UnmatchedRow {
    return_id: i32,
    returned_on: String,
    membership: String,
    item_number: String,
    product_name: String,
    quantity: i32,
    refund: String,
    /// The date and place of the purchase of the Suggested Match.
    suggested: Option<String>,
}

#[derive(Template)]
#[template(path = "return.html")]
struct ReturnPage {
    shell: Shell,
    error: Option<String>,
    id: i32,
    returned_on: String,
    membership: String,
    added_by: Option<String>,
    needs_review: bool,
    review_note: Option<String>,
    /// The document to show beside the lines while it Needs Review.
    review_photo: Option<i32>,
    lines: Vec<LineRow>,
    refund_total: String,
    documents: Vec<DocumentRow>,
    /// Whether Corg has the document it read the return from, and so
    /// offers to read it again.
    can_read_again: bool,
    max_document_megabytes: usize,
}

struct LineRow {
    id: i32,
    item_number: String,
    product_id: i32,
    product_name: String,
    quantity: i32,
    refund: String,
    /// The purchase line of the confirmed match. Without one the line is
    /// Unmatched, and `choices` are what it can be matched to.
    matched: Option<MatchedRow>,
    choices: Vec<Choice>,
    /// The date and place of the purchase of the Suggested Match, which is
    /// the choice the form starts on.
    suggested: Option<String>,
}

struct MatchedRow {
    purchase_id: i32,
    purchased_on: String,
    /// The warehouse, or the order number of an Online Order.
    bought: String,
}

/// A purchase line that a return line can be matched to.
struct Choice {
    purchase_line_id: i32,
    purchased_on: String,
    bought: String,
    quantity: i32,
    kept_quantity: i32,
    /// This is the Suggested Match.
    suggested: bool,
}

#[derive(Template)]
#[template(path = "return_form.html")]
struct ReturnFormPage {
    shell: Shell,
    error: Option<String>,
    heading: &'static str,
    button: &'static str,
    action: String,
    memberships: Vec<MembershipChoice>,
    entered: Entered,
}

/// What the return form holds: what a person typed, or what is recorded.
#[derive(Default)]
struct Entered {
    returned_on: String,
    membership_id: String,
    lines: Vec<EnteredLine>,
    refund_total: String,
}

#[derive(Default)]
struct EnteredLine {
    /// The return line that is being corrected. Empty for a new line.
    id: String,
    item_number: String,
    product_name: String,
    quantity: String,
    refund: String,
}

impl EnteredLine {
    fn is_empty(&self) -> bool {
        [&self.item_number, &self.product_name, &self.refund]
            .iter()
            .all(|field| field.trim().is_empty())
    }
}

impl Entered {
    fn from_fields(fields: Fields) -> Self {
        let mut entered = Self::default();
        for (name, value) in fields {
            let line = entered.lines.last_mut();
            match (name.as_str(), line) {
                ("returned_on", _) => entered.returned_on = value,
                ("membership_id", _) => entered.membership_id = value,
                ("refund_total", _) => entered.refund_total = value,
                // Each line of the form starts with its item number.
                ("item_number", _) => entered.lines.push(EnteredLine {
                    item_number: value,
                    ..Default::default()
                }),
                ("line_id", Some(line)) => line.id = value,
                ("product_name", Some(line)) => line.product_name = value,
                ("quantity", Some(line)) => line.quantity = value,
                ("refund", Some(line)) => line.refund = value,
                _ => {}
            }
        }
        entered
    }

    fn from_return(a_return: &Return) -> Self {
        Self {
            returned_on: a_return.returned_on.clone(),
            membership_id: a_return.membership.id.to_string(),
            lines: a_return
                .lines
                .iter()
                .map(|line| EnteredLine {
                    id: line.id.to_string(),
                    item_number: line.product.item_number.clone(),
                    product_name: line.product.name.clone(),
                    quantity: line.quantity.to_string(),
                    refund: money::dollars(line.refund_cents),
                })
                .collect(),
            refund_total: money::dollars(a_return.refund_total_cents),
        }
    }

    fn with_empty_lines(mut self) -> Self {
        self.lines
            .extend((0..EMPTY_LINES).map(|_| EnteredLine::default()));
        self
    }

    /// Reads what was typed. Empty lines are left out, which also removes
    /// a recorded line that a person emptied.
    fn details(&self) -> Result<ReturnDetails, Error> {
        let invalid = |message: String| Error::Invalid(message);
        let mut lines = Vec::new();
        for line in self.lines.iter().filter(|line| !line.is_empty()) {
            let item_number = line.item_number.trim();
            let id = match line.id.as_str() {
                "" => None,
                id => Some(id.parse().map_err(|_| {
                    invalid("A return line does not belong to this return.".to_owned())
                })?),
            };
            let quantity = match line.quantity.trim() {
                "" => QUANTITY_WHEN_LEFT_OUT,
                quantity => quantity.parse().map_err(|_| {
                    invalid(format!(
                        "Enter the quantity of item number {item_number} as a whole number."
                    ))
                })?,
            };
            let refund_cents = money::cents(&line.refund).ok_or_else(|| {
                invalid(format!(
                    "Enter the refund for item number {item_number} in dollars and cents, for example 12.99."
                ))
            })?;
            lines.push(ReturnLineDetails {
                id,
                item_number: item_number.to_owned(),
                name: line.product_name.clone(),
                quantity,
                refund_cents,
            });
        }
        Ok(ReturnDetails {
            returned_on: self.returned_on.clone(),
            membership_id: self.membership_id.parse().map_err(|_| not_a_membership())?,
            lines,
            refund_total_cents: money::cents(&self.refund_total).ok_or_else(|| {
                invalid(
                    "Enter the refund total in dollars and cents, for example 56.02.".to_owned(),
                )
            })?,
        })
    }
}

/// Which return a form is for.
enum FormFor {
    NewReturn,
    Correction(i32),
}

async fn return_form(
    corg: &Corg,
    shell: Shell,
    form_for: &FormFor,
    entered: Entered,
    error: Option<String>,
) -> Result<Response, WebError> {
    let memberships = corg.memberships().await?;
    let memberships = memberships
        .into_iter()
        .map(|membership| MembershipChoice {
            chosen: membership.id.to_string() == entered.membership_id,
            id: membership.id,
            name: membership.name,
        })
        .collect();
    let status = match error {
        Some(_) => StatusCode::UNPROCESSABLE_ENTITY,
        None => StatusCode::OK,
    };
    let (heading, button, action) = match form_for {
        FormFor::NewReturn => ("Record a Return", "Record Return", "/returns".to_owned()),
        FormFor::Correction(id) => (
            "Correct a Return",
            "Save Corrections",
            format!("/returns/{id}"),
        ),
    };
    let template = ReturnFormPage {
        shell,
        error,
        heading,
        button,
        action,
        memberships,
        entered,
    };
    Ok(page(status, template))
}

async fn returns_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let returns = corg.returns().await?;
    let returns = returns
        .into_iter()
        .map(|a_return| ReturnRow {
            id: a_return.id,
            returned_on: a_return.returned_on,
            membership: a_return.membership.name,
            refund_total: money::dollars(a_return.refund_total_cents),
            needs_review: a_return.needs_review,
        })
        .collect();
    let template = ReturnsPage {
        shell: Shell::of(&session.person),
        returns,
    };
    Ok(page(StatusCode::OK, template))
}

async fn unmatched_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let lines = corg.unmatched_return_lines().await?;
    let lines = lines
        .into_iter()
        .map(|line| UnmatchedRow {
            return_id: line.of_return.id,
            returned_on: line.of_return.returned_on,
            membership: line.of_return.membership.name,
            item_number: line.product.item_number,
            product_name: line.product.name,
            quantity: line.quantity,
            refund: money::dollars(line.refund_cents),
            suggested: line.suggested_match.map(|suggested| {
                let purchase = suggested.purchase;
                format!(
                    "{} {}",
                    purchase.purchased_on,
                    bought(purchase.warehouse, purchase.order_number)
                )
            }),
        })
        .collect();
    let template = UnmatchedPage {
        shell: Shell::of(&session.person),
        lines,
    };
    Ok(page(StatusCode::OK, template))
}

async fn new_return_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let entered = Entered::default().with_empty_lines();
    return_form(
        &corg,
        Shell::of(&session.person),
        &FormFor::NewReturn,
        entered,
        None,
    )
    .await
}

async fn correct_return_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    let a_return = corg.a_return(id).await?;
    let entered = Entered::from_return(&a_return).with_empty_lines();
    let name = Shell::of(&session.person);
    return_form(&corg, name, &FormFor::Correction(id), entered, None).await
}

async fn correct_return(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    save_return(&corg, session, FormFor::Correction(id), fields).await
}

async fn record_return(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    save_return(&corg, session, FormFor::NewReturn, fields).await
}

/// Records or corrects a return from a sent form, and shows the form again
/// when it asks for more lines or cannot be saved.
async fn save_return(
    corg: &Corg,
    session: super::Session,
    form_for: FormFor,
    fields: Fields,
) -> Result<Response, WebError> {
    let more_lines = fields.iter().any(|(name, _)| name == "more");
    let entered = Entered::from_fields(fields);
    let shell = Shell::of(&session.person);
    if more_lines {
        let entered = entered.with_empty_lines();
        return return_form(corg, shell, &form_for, entered, None).await;
    }
    let saved = match (entered.details(), &form_for) {
        (Ok(details), FormFor::NewReturn) => corg.record_return(&session.person, details).await,
        (Ok(details), FormFor::Correction(id)) => corg.correct_return(*id, details).await,
        (Err(error), _) => Err(error),
    };
    match saved {
        Ok(saved) => Ok(Redirect::to(&format!("/returns/{}", saved.id)).into_response()),
        Err(Error::Invalid(message)) => {
            return_form(corg, shell, &form_for, entered, Some(message)).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn return_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    show_return(&corg, Shell::of(&session.person), id, StatusCode::OK, None).await
}

/// The page of a return, with what was wrong with a match or with a file
/// sent to attach to it.
pub(super) async fn show_return(
    corg: &Corg,
    shell: Shell,
    id: i32,
    status: StatusCode,
    error: Option<String>,
) -> Result<Response, WebError> {
    let a_return = corg.a_return(id).await?;
    let mut choices = corg.purchase_lines_to_choose_from(&a_return).await?;
    let documents = document_rows(
        corg.return_documents(id).await?,
        a_return.read_from_document_id,
    );
    let lines = a_return
        .lines
        .into_iter()
        .map(|line| {
            let suggested_id = line.suggested_match.as_ref().map(|suggested| suggested.id);
            LineRow {
                id: line.id,
                item_number: line.product.item_number,
                product_id: line.product.id,
                product_name: line.product.name,
                quantity: line.quantity,
                refund: money::dollars(line.refund_cents),
                matched: line.purchase_line.map(|purchase_line| MatchedRow {
                    purchase_id: purchase_line.purchase.id,
                    purchased_on: purchase_line.purchase.purchased_on,
                    bought: bought(
                        purchase_line.purchase.warehouse,
                        purchase_line.purchase.order_number,
                    ),
                }),
                choices: choices
                    .remove(&line.id)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|choice| Choice {
                        purchase_line_id: choice.id,
                        purchased_on: choice.purchase.purchased_on,
                        bought: bought(choice.purchase.warehouse, choice.purchase.order_number),
                        quantity: choice.quantity,
                        kept_quantity: choice.kept_quantity,
                        suggested: Some(choice.id) == suggested_id,
                    })
                    .collect(),
                suggested: line.suggested_match.map(|suggested| {
                    let purchase = suggested.purchase;
                    format!(
                        "{} {}",
                        purchase.purchased_on,
                        bought(purchase.warehouse, purchase.order_number)
                    )
                }),
            }
        })
        .collect();
    let template = ReturnPage {
        shell,
        error,
        id: a_return.id,
        returned_on: a_return.returned_on,
        membership: a_return.membership.name,
        added_by: a_return.added_by,
        review_photo: review_photo(a_return.needs_review, &documents),
        needs_review: a_return.needs_review,
        review_note: a_return.review_note,
        lines,
        refund_total: money::dollars(a_return.refund_total_cents),
        documents,
        can_read_again: a_return.read_from_document_id.is_some(),
        max_document_megabytes: MAX_DOCUMENT_MEGABYTES,
    };
    Ok(page(status, template))
}

/// Goes back to the return, or shows it with why the change was refused.
async fn after_change<T>(
    corg: &Corg,
    shell: Shell,
    id: i32,
    changed: Result<T, Error>,
) -> Result<Response, WebError> {
    match changed {
        Ok(_) => Ok(Redirect::to(&format!("/returns/{id}")).into_response()),
        Err(error @ (Error::Invalid(_) | Error::DocumentTooLarge | Error::UnsupportedDocument)) => {
            let (status, message) = crate::http::describe(&error);
            show_return(corg, shell, id, status, Some(message)).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn confirm_match(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
    Form(chosen): Form<ChosenPurchaseLine>,
) -> Result<Response, WebError> {
    let matched = corg
        .confirm_match(&session.person, id, line_id, chosen)
        .await;
    after_change(&corg, Shell::of(&session.person), id, matched).await
}

async fn undo_match(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
) -> Result<Response, WebError> {
    let undone = corg.undo_match(id, line_id).await;
    after_change(&corg, Shell::of(&session.person), id, undone).await
}

async fn attach_document(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    form: Result<Multipart, MultipartRejection>,
) -> Result<Response, WebError> {
    let attached = match documents::upload(form).await {
        Ok(upload) => {
            corg.attach_document_to_return(&session.person, id, &upload.name, upload.contents)
                .await
        }
        Err(error) => Err(error),
    };
    after_change(&corg, Shell::of(&session.person), id, attached).await
}
