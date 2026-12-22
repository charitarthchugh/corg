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
    SignedIn, WebError, page,
    purchases::{
        DocumentRow, EMPTY_LINES, Fields, MembershipChoice, bought, document_rows, review_photo,
    },
};
use crate::{
    app::{
        Corg, Error,
        documents::MAX_DOCUMENT_BYTES,
        returns::{ChosenPurchaseLine, ReturnDetails, ReturnLineDetails},
    },
    http::{AppState, documents},
    money,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/returns", get(returns_page).post(record_return))
        .route("/returns/new", get(new_return_page))
        .route("/returns/unmatched", get(unmatched_page))
        .route("/returns/{id}", get(return_page))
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
    signed_in_as: String,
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
    signed_in_as: String,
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
    signed_in_as: String,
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
    signed_in_as: String,
    error: Option<String>,
    memberships: Vec<MembershipChoice>,
    entered: Entered,
}

/// What the return form holds: what a person typed.
#[derive(Default)]
struct Entered {
    returned_on: String,
    membership_id: String,
    lines: Vec<EnteredLine>,
    refund_total: String,
}

#[derive(Default)]
struct EnteredLine {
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
                ("product_name", Some(line)) => line.product_name = value,
                ("quantity", Some(line)) => line.quantity = value,
                ("refund", Some(line)) => line.refund = value,
                _ => {}
            }
        }
        entered
    }

    fn with_empty_lines(mut self) -> Self {
        self.lines
            .extend((0..EMPTY_LINES).map(|_| EnteredLine::default()));
        self
    }

    /// Reads what was typed. Empty lines are left out.
    fn details(&self) -> Result<ReturnDetails, Error> {
        let invalid = |message: String| Error::Invalid(message);
        let mut lines = Vec::new();
        for line in self.lines.iter().filter(|line| !line.is_empty()) {
            let item_number = line.item_number.trim();
            let quantity = match line.quantity.trim() {
                "" => 1,
                quantity => quantity.parse().map_err(|_| {
                    invalid(format!(
                        "Enter the quantity of item {item_number} as a whole number."
                    ))
                })?,
            };
            let refund_cents = money::cents(&line.refund).ok_or_else(|| {
                invalid(format!(
                    "Enter the refund for item {item_number} in dollars and cents, like 12.99."
                ))
            })?;
            lines.push(ReturnLineDetails {
                item_number: item_number.to_owned(),
                name: line.product_name.clone(),
                quantity,
                refund_cents,
            });
        }
        Ok(ReturnDetails {
            returned_on: self.returned_on.clone(),
            membership_id: self
                .membership_id
                .parse()
                .map_err(|_| invalid("Choose one of the household's memberships.".to_owned()))?,
            lines,
            refund_total_cents: money::cents(&self.refund_total).ok_or_else(|| {
                invalid("Enter the refund total in dollars and cents, like 56.02.".to_owned())
            })?,
        })
    }
}

async fn return_form(
    corg: &Corg,
    signed_in_as: String,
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
    let template = ReturnFormPage {
        signed_in_as,
        error,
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
        signed_in_as: session.person.name,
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
        signed_in_as: session.person.name,
        lines,
    };
    Ok(page(StatusCode::OK, template))
}

async fn new_return_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let entered = Entered::default().with_empty_lines();
    return_form(&corg, session.person.name, entered, None).await
}

/// Records a return from the sent form, and shows the form again when it
/// asks for more lines or cannot be recorded.
async fn record_return(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    let more_lines = fields.iter().any(|(name, _)| name == "more");
    let entered = Entered::from_fields(fields);
    let signed_in_as = session.person.name.clone();
    if more_lines {
        return return_form(&corg, signed_in_as, entered.with_empty_lines(), None).await;
    }
    let recorded = match entered.details() {
        Ok(details) => corg.record_return(&session.person, details).await,
        Err(error) => Err(error),
    };
    match recorded {
        Ok(recorded) => Ok(Redirect::to(&format!("/returns/{}", recorded.id)).into_response()),
        Err(Error::Invalid(message)) => {
            return_form(&corg, signed_in_as, entered, Some(message)).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn return_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    show_return(&corg, session.person.name, id, StatusCode::OK, None).await
}

/// The page of a return, with what was wrong with a match or with a file
/// sent to attach to it.
async fn show_return(
    corg: &Corg,
    signed_in_as: String,
    id: i32,
    status: StatusCode,
    error: Option<String>,
) -> Result<Response, WebError> {
    let a_return = corg.a_return(id).await?;
    let mut choices = corg.purchase_lines_to_choose_from(&a_return).await?;
    let documents = document_rows(corg.return_documents(id).await?);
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
        signed_in_as,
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
        max_document_megabytes: MAX_DOCUMENT_BYTES / (1024 * 1024),
    };
    Ok(page(status, template))
}

/// Goes back to the return, or shows it with why the change was refused.
async fn after_change<T>(
    corg: &Corg,
    signed_in_as: String,
    id: i32,
    changed: Result<T, Error>,
) -> Result<Response, WebError> {
    match changed {
        Ok(_) => Ok(Redirect::to(&format!("/returns/{id}")).into_response()),
        Err(error @ (Error::Invalid(_) | Error::DocumentTooLarge | Error::UnsupportedDocument)) => {
            let (status, message) = crate::http::describe(&error);
            show_return(corg, signed_in_as, id, status, Some(message)).await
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
    after_change(&corg, session.person.name, id, matched).await
}

async fn undo_match(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
) -> Result<Response, WebError> {
    let undone = corg.undo_match(id, line_id).await;
    after_change(&corg, session.person.name, id, undone).await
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
    after_change(&corg, session.person.name, id, attached).await
}
