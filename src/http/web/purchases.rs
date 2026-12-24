use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};

use super::{Shell, SignedIn, WebError, page};
use crate::{
    app::{
        Corg, Error,
        documents::{Document, MAX_DOCUMENT_MEGABYTES},
        memberships::{Cardholder, Membership, MembershipDetails},
        online_orders::{OnlineOrderDetails, Progress},
        price_adjustments::PriceAdjustmentDetails,
        purchases::{
            Purchase, PurchaseLineDetails, QUANTITY_WHEN_LEFT_OUT, WarehousePurchaseDetails,
            not_a_membership,
        },
    },
    db::{document::MediaType, purchase::Kind},
    http::AppState,
    money, size,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/memberships", get(memberships_page).post(add_membership))
        .route("/memberships/{id}", post(rename_membership))
        .route("/memberships/{id}/cardholders", post(add_cardholder))
        .route(
            "/memberships/{id}/cardholders/{person_id}/remove",
            post(remove_cardholder),
        )
        .route("/purchases", get(purchases_page).post(record_purchase))
        .route("/purchases/new", get(new_purchase_page))
        .route("/purchases/{id}", get(purchase_page).post(correct_purchase))
        .route("/purchases/{id}/edit", get(correct_purchase_page))
        .route(
            "/purchases/{id}/lines/{line_id}/progress",
            post(change_progress),
        )
        .route(
            "/purchases/{id}/lines/{line_id}/price-adjustments",
            post(record_price_adjustment),
        )
        .route(
            "/purchases/{id}/lines/{line_id}/price-adjustments/{adjustment_id}",
            post(correct_price_adjustment),
        )
        .route(
            "/purchases/{id}/lines/{line_id}/price-adjustments/{adjustment_id}/remove",
            post(remove_price_adjustment),
        )
        .route("/online-orders", post(record_online_order))
        .route("/online-orders/{id}", post(correct_online_order))
        .route("/online-orders/new", get(new_online_order_page))
}

/// The form fields as the browser sent them, in the order of the page.
pub(super) type Fields = Vec<(String, String)>;

/// How many empty lines a purchase form offers, and how many "More lines" adds.
pub(super) const EMPTY_LINES: usize = 5;

#[derive(Template)]
#[template(path = "memberships.html")]
struct MembershipsPage {
    shell: Shell,
    error: Option<String>,
    memberships: Vec<MembershipRow>,
}

struct MembershipRow {
    membership: Membership,
    /// The people who can be put on it as a Cardholder.
    can_be_put_on: Vec<Cardholder>,
}

/// The person chosen in the form that adds a Cardholder.
#[derive(serde::Deserialize)]
struct ChosenPerson {
    person_id: i32,
}

#[derive(Template)]
#[template(path = "purchases.html")]
struct PurchasesPage {
    shell: Shell,
    purchases: Vec<PurchaseRow>,
}

struct PurchaseRow {
    id: i32,
    purchased_on: String,
    /// The warehouse, or the order number of an Online Order.
    bought: String,
    membership: String,
    total: String,
    needs_review: bool,
}

#[derive(Template)]
#[template(path = "purchase.html")]
struct PurchasePage {
    shell: Shell,
    error: Option<String>,
    id: i32,
    purchased_on: String,
    /// Only a Warehouse Purchase has one.
    warehouse: Option<String>,
    /// Only an Online Order has one, and shipping, fees and progress.
    order_number: Option<String>,
    membership: String,
    added_by: Option<String>,
    lines: Vec<LineRow>,
    shipping: String,
    fees: String,
    /// Empty for a purchase without an order-wide discount.
    order_discount: String,
    tax: String,
    total: String,
    documents: Vec<DocumentRow>,
    /// Whether Corg has the document it read the purchase from, and so
    /// offers to read it again.
    can_read_again: bool,
    max_document_megabytes: usize,
    needs_review: bool,
    /// Why it Needs Review, as found when it was imported.
    review_note: Option<String>,
    /// The document to show beside the lines while it Needs Review.
    review_photo: Option<i32>,
}

pub(super) struct DocumentRow {
    pub(super) id: i32,
    pub(super) name: String,
    pub(super) kind: &'static str,
    pub(super) size: String,
    pub(super) is_photo: bool,
    /// Whether the purchase or return was read from this document. Such
    /// a document cannot be removed.
    pub(super) read_from: bool,
}

/// The photo to check a purchase or return against while it Needs Review:
/// the first of its documents that is one.
pub(super) fn review_photo(needs_review: bool, documents: &[DocumentRow]) -> Option<i32> {
    let photo = documents.iter().find(|document| document.is_photo)?;
    needs_review.then_some(photo.id)
}

/// Documents as the page of their purchase or return lists them.
pub(super) fn document_rows(documents: Vec<Document>, read_from: Option<i32>) -> Vec<DocumentRow> {
    documents
        .into_iter()
        .map(|document| DocumentRow {
            read_from: read_from == Some(document.id),
            id: document.id,
            name: document.name,
            kind: match document.media_type {
                MediaType::Pdf => "PDF",
                MediaType::Jpeg => "JPEG",
                MediaType::Png => "PNG",
                MediaType::Html => "Saved page",
            },
            size: size::readable(u64::try_from(document.size_bytes).unwrap_or_default()),
            is_photo: matches!(document.media_type, MediaType::Jpeg | MediaType::Png),
        })
        .collect()
}

struct LineRow {
    id: i32,
    item_number: String,
    product_id: i32,
    product_name: String,
    is_service: bool,
    /// Empty for a product without a category.
    category: String,
    quantity: i32,
    price: String,
    progress: Progress,
    /// A badge for each stage of the progress, such as `1 Ordered` and `2 Shipped`.
    stages: Vec<Stage>,
    /// Empty for a line without a discount.
    discount: String,
    price_paid: String,
    /// What the line's Price Adjustments add up to. Empty when it has none.
    price_adjustments_total: String,
    price_adjustments: Vec<PriceAdjustmentRow>,
}

struct PriceAdjustmentRow {
    id: i32,
    adjusted_on: String,
    amount: String,
}

/// The date and amount a person typed for a Price Adjustment.
#[derive(serde::Deserialize)]
struct EnteredPriceAdjustment {
    #[serde(default)]
    adjusted_on: String,
    #[serde(default)]
    amount: String,
}

impl EnteredPriceAdjustment {
    fn details(self) -> Result<PriceAdjustmentDetails, Error> {
        let amount_cents = money::cents(&self.amount).ok_or_else(|| {
            Error::Invalid(
                "Enter the Price Adjustment in dollars and cents, for example 4.00.".to_owned(),
            )
        })?;
        Ok(PriceAdjustmentDetails {
            adjusted_on: self.adjusted_on,
            amount_cents,
        })
    }
}

/// Part of a line's quantity at one stage of its progress, as a badge.
struct Stage {
    /// Such as `Delivered`, or `2 Shipped` on a line that is split.
    words: String,
    /// How the badge is styled.
    style: &'static str,
}

/// The progress as a person reads it, a badge for each stage the line has
/// reached. A line wholly at one stage needs no quantities.
fn stages(progress: &Progress, quantity: i32) -> Vec<Stage> {
    let stages = [
        (progress.ordered, "Ordered", ""),
        (progress.shipped, "Shipped", "accent"),
        (progress.delivered, "Delivered", "success"),
        (progress.cancelled, "Cancelled", "danger"),
    ];
    let reached = stages.into_iter().filter(|(part, _, _)| *part != 0);
    reached
        .map(|(part, stage, style)| Stage {
            words: match part == quantity {
                true => stage.to_owned(),
                false => format!("{part} {stage}"),
            },
            style,
        })
        .collect()
}

/// Where a purchase was made: its warehouse, or its order number.
pub(super) fn bought(warehouse: Option<String>, order_number: Option<String>) -> String {
    match (warehouse, order_number) {
        (Some(warehouse), _) => warehouse,
        (None, Some(order_number)) => format!("Online Order {order_number}"),
        (None, None) => String::new(),
    }
}

/// The quantities a person typed to change a line's progress.
#[derive(serde::Deserialize)]
struct EnteredProgress {
    #[serde(default)]
    ordered: String,
    #[serde(default)]
    shipped: String,
    #[serde(default)]
    delivered: String,
    #[serde(default)]
    cancelled: String,
}

impl EnteredProgress {
    /// Reads what was typed. An empty quantity is none.
    fn progress(&self) -> Result<Progress, Error> {
        let quantity = |entered: &str| match entered.trim() {
            "" => Ok(0),
            entered => entered
                .parse()
                .map_err(|_| Error::Invalid("Enter each quantity as a whole number.".to_owned())),
        };
        Ok(Progress {
            ordered: quantity(&self.ordered)?,
            shipped: quantity(&self.shipped)?,
            delivered: quantity(&self.delivered)?,
            cancelled: quantity(&self.cancelled)?,
        })
    }
}

#[derive(Template)]
#[template(path = "purchase_form.html")]
struct PurchaseFormPage {
    shell: Shell,
    error: Option<String>,
    /// The purchase that already has the order number a person entered.
    already_recorded: Option<i32>,
    /// The purchase in Trash that has the order number a person entered.
    in_trash: Option<i32>,
    online: bool,
    heading: &'static str,
    button: &'static str,
    action: String,
    memberships: Vec<MembershipChoice>,
    /// The warehouses to choose from. An Online Order has none.
    warehouses: Vec<String>,
    entered: Entered,
}

pub(super) struct MembershipChoice {
    pub(super) id: i32,
    pub(super) name: String,
    pub(super) chosen: bool,
}

/// What a purchase form holds: what a person typed, or what is recorded.
#[derive(Default)]
struct Entered {
    purchased_on: String,
    warehouse: String,
    order_number: String,
    membership_id: String,
    lines: Vec<EnteredLine>,
    shipping: String,
    fees: String,
    order_discount: String,
    tax: String,
    total: String,
}

#[derive(Default)]
struct EnteredLine {
    id: String,
    item_number: String,
    product_name: String,
    quantity: String,
    price: String,
    discount: String,
}

/// A discount, or another amount that may be left out, as a form or page
/// holds it: nothing when there is none.
fn discount(cents: i64) -> String {
    match cents {
        0 => String::new(),
        cents => money::dollars(cents),
    }
}

impl EnteredLine {
    fn is_empty(&self) -> bool {
        [&self.item_number, &self.product_name, &self.price]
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
                ("purchased_on", _) => entered.purchased_on = value,
                ("warehouse", _) => entered.warehouse = value,
                ("order_number", _) => entered.order_number = value,
                ("shipping", _) => entered.shipping = value,
                ("fees", _) => entered.fees = value,
                ("membership_id", _) => entered.membership_id = value,
                ("order_discount", _) => entered.order_discount = value,
                ("tax", _) => entered.tax = value,
                ("total", _) => entered.total = value,
                // Each line of the form starts with its id.
                ("line_id", _) => entered.lines.push(EnteredLine {
                    id: value,
                    ..Default::default()
                }),
                ("item_number", Some(line)) => line.item_number = value,
                ("product_name", Some(line)) => line.product_name = value,
                ("quantity", Some(line)) => line.quantity = value,
                ("price", Some(line)) => line.price = value,
                ("discount", Some(line)) => line.discount = value,
                _ => {}
            }
        }
        entered
    }

    fn from_purchase(purchase: &Purchase) -> Self {
        Self {
            purchased_on: purchase.purchased_on.clone(),
            warehouse: purchase.warehouse.clone().unwrap_or_default(),
            order_number: purchase.order_number.clone().unwrap_or_default(),
            shipping: purchase.shipping_cents.map(discount).unwrap_or_default(),
            fees: purchase.fees_cents.map(discount).unwrap_or_default(),
            membership_id: purchase.membership.id.to_string(),
            lines: purchase
                .lines
                .iter()
                .map(|line| EnteredLine {
                    id: line.id.to_string(),
                    item_number: line.product.item_number.clone(),
                    product_name: line.product.name.clone(),
                    quantity: line.quantity.to_string(),
                    price: money::dollars(line.price_cents),
                    discount: discount(line.discount_cents),
                })
                .collect(),
            order_discount: discount(purchase.order_discount_cents),
            tax: money::dollars(purchase.tax_cents),
            total: money::dollars(purchase.total_cents),
        }
    }

    fn with_empty_lines(mut self) -> Self {
        self.lines
            .extend((0..EMPTY_LINES).map(|_| EnteredLine::default()));
        self
    }

    /// Reads what was typed. Empty lines are left out, which also removes a
    /// recorded line that a person emptied.
    fn details(&self) -> Result<WarehousePurchaseDetails, Error> {
        Ok(WarehousePurchaseDetails {
            purchased_on: self.purchased_on.clone(),
            warehouse: self.warehouse.clone(),
            membership_id: self.membership()?,
            lines: self.line_details()?,
            order_discount_cents: optional_amount(
                &self.order_discount,
                "order-wide discount",
                "10.00",
            )?,
            tax_cents: optional_amount(&self.tax, "tax", "2.05")?,
            total_cents: self.total_cents()?,
        })
    }

    /// Reads what was typed about an Online Order.
    fn online_order_details(&self) -> Result<OnlineOrderDetails, Error> {
        Ok(OnlineOrderDetails {
            order_number: self.order_number.clone(),
            purchased_on: self.purchased_on.clone(),
            membership_id: self.membership()?,
            lines: self.line_details()?,
            order_discount_cents: optional_amount(
                &self.order_discount,
                "order-wide discount",
                "10.00",
            )?,
            shipping_cents: optional_amount(&self.shipping, "shipping", "5.99")?,
            fees_cents: optional_amount(&self.fees, "fees", "2.50")?,
            tax_cents: optional_amount(&self.tax, "tax", "2.05")?,
            total_cents: self.total_cents()?,
        })
    }

    fn membership(&self) -> Result<i32, Error> {
        self.membership_id.parse().map_err(|_| not_a_membership())
    }

    fn total_cents(&self) -> Result<i64, Error> {
        money::cents(&self.total).ok_or_else(|| {
            Error::Invalid("Enter the total in dollars and cents, for example 56.02.".to_owned())
        })
    }

    fn line_details(&self) -> Result<Vec<PurchaseLineDetails>, Error> {
        let invalid = |message: String| Error::Invalid(message);
        let mut lines = Vec::new();
        for line in self.lines.iter().filter(|line| !line.is_empty()) {
            let item_number = line.item_number.trim();
            let id = match line.id.as_str() {
                "" => None,
                id => Some(id.parse().map_err(|_| {
                    invalid("A purchase line does not belong to this purchase.".to_owned())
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
            let price_cents = money::cents(&line.price).ok_or_else(|| {
                invalid(format!(
                    "Enter the price of item number {item_number} in dollars and cents, for example 12.99."
                ))
            })?;
            let discount_cents = match line.discount.trim() {
                "" => 0,
                discount => money::cents(discount).ok_or_else(|| {
                    invalid(format!(
                        "Enter the discount on item number {item_number} in dollars and cents, for example 4.00."
                    ))
                })?,
            };
            lines.push(PurchaseLineDetails {
                id,
                item_number: item_number.to_owned(),
                name: line.product_name.clone(),
                quantity,
                price_cents,
                discount_cents,
            });
        }
        Ok(lines)
    }
}

/// The cents in an amount that may be left empty, which is none.
fn optional_amount(entered: &str, amount: &str, example: &str) -> Result<i64, Error> {
    match entered.trim() {
        "" => Ok(0),
        entered => money::cents(entered).ok_or_else(|| {
            Error::Invalid(format!(
                "Enter the {amount} in dollars and cents, for example {example}."
            ))
        }),
    }
}

/// Which purchase a form is for.
enum FormFor {
    NewPurchase,
    NewOnlineOrder,
    Correction(i32),
    OnlineOrderCorrection(i32),
}

impl FormFor {
    /// Whether the form is for an Online Order, with its order number,
    /// shipping and fees in place of a warehouse.
    fn is_online(&self) -> bool {
        matches!(self, Self::NewOnlineOrder | Self::OnlineOrderCorrection(_))
    }
}

async fn purchase_form(
    corg: &Corg,
    shell: Shell,
    form_for: &FormFor,
    entered: Entered,
    error: Option<Error>,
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
    let warehouses = if form_for.is_online() {
        Vec::new()
    } else {
        let choices = corg.warehouse_choices().await?;
        let costco = choices.costco.iter().map(|warehouse| &warehouse.label);
        let others = costco
            .filter(|label| !choices.used.contains(label))
            .cloned();
        choices.used.iter().cloned().chain(others).collect()
    };
    let (heading, button, action) = match form_for {
        FormFor::NewPurchase => (
            "Record a Warehouse Purchase",
            "Record Purchase",
            "/purchases".to_owned(),
        ),
        FormFor::NewOnlineOrder => (
            "Record an Online Order",
            "Record Order",
            "/online-orders".to_owned(),
        ),
        FormFor::Correction(id) => (
            "Correct a Warehouse Purchase",
            "Save Corrections",
            format!("/purchases/{id}"),
        ),
        FormFor::OnlineOrderCorrection(id) => (
            "Correct an Online Order",
            "Save Corrections",
            format!("/online-orders/{id}"),
        ),
    };
    let already_recorded = match error {
        Some(Error::OrderAlreadyRecorded { purchase_id, .. }) => Some(purchase_id),
        _ => None,
    };
    let in_trash = match error {
        Some(Error::OrderInTrash { purchase_id, .. }) => Some(purchase_id),
        _ => None,
    };
    let (status, error) = match &error {
        Some(error) => {
            let (status, message) = crate::http::describe(error);
            (status, Some(message))
        }
        None => (StatusCode::OK, None),
    };
    let template = PurchaseFormPage {
        shell,
        error,
        already_recorded,
        in_trash,
        online: form_for.is_online(),
        heading,
        button,
        action,
        memberships,
        warehouses,
        entered,
    };
    Ok(page(status, template))
}

/// Records or corrects a purchase from a sent form, and shows the form again
/// when it asks for more lines or cannot be recorded.
async fn save_purchase(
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
        return purchase_form(corg, shell, &form_for, entered, None).await;
    }
    let saved = match &form_for {
        FormFor::NewPurchase => match entered.details() {
            Ok(details) => {
                corg.record_warehouse_purchase(&session.person, details)
                    .await
            }
            Err(error) => Err(error),
        },
        FormFor::NewOnlineOrder => match entered.online_order_details() {
            Ok(details) => corg.record_online_order(&session.person, details).await,
            Err(error) => Err(error),
        },
        FormFor::Correction(id) => match entered.details() {
            Ok(details) => corg.correct_purchase(*id, details).await,
            Err(error) => Err(error),
        },
        FormFor::OnlineOrderCorrection(id) => match entered.online_order_details() {
            Ok(details) => corg.correct_online_order(*id, details).await,
            Err(error) => Err(error),
        },
    };
    match saved {
        Ok(purchase) => Ok(Redirect::to(&format!("/purchases/{}", purchase.id)).into_response()),
        Err(
            error @ (Error::Invalid(_)
            | Error::OrderAlreadyRecorded { .. }
            | Error::OrderInTrash { .. }),
        ) => purchase_form(corg, shell, &form_for, entered, Some(error)).await,
        Err(error) => Err(error.into()),
    }
}

/// The memberships page, with what went wrong when a change did not work.
async fn memberships(
    corg: &Corg,
    session: super::Session,
    status: StatusCode,
    error: Option<String>,
) -> Result<Response, WebError> {
    let household = corg.people_for_memberships().await?;
    let memberships = corg.memberships_with_cardholders().await?;
    let memberships = memberships.into_iter().map(|membership| MembershipRow {
        can_be_put_on: membership.can_be_put_on(&household),
        membership,
    });
    let template = MembershipsPage {
        shell: Shell::of(&session.person),
        error,
        memberships: memberships.collect(),
    };
    Ok(page(status, template))
}

async fn memberships_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    memberships(&corg, session, StatusCode::OK, None).await
}

/// Goes back to the memberships, or shows them with what was wrong.
async fn after_membership_change<T>(
    corg: &Corg,
    session: super::Session,
    changed: Result<T, Error>,
) -> Result<Response, WebError> {
    match changed {
        Ok(_) => Ok(Redirect::to("/memberships").into_response()),
        Err(error @ (Error::Invalid(_) | Error::MembershipFull)) => {
            let (status, message) = crate::http::describe(&error);
            memberships(corg, session, status, Some(message)).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn add_membership(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(details): Form<MembershipDetails>,
) -> Result<Response, WebError> {
    let added = corg.add_membership(details).await;
    after_membership_change(&corg, session, added).await
}

async fn rename_membership(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(details): Form<MembershipDetails>,
) -> Result<Response, WebError> {
    let renamed = corg.rename_membership(id, details).await;
    after_membership_change(&corg, session, renamed).await
}

async fn add_cardholder(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(chosen): Form<ChosenPerson>,
) -> Result<Response, WebError> {
    let added = corg.add_cardholder(id, chosen.person_id).await;
    after_membership_change(&corg, session, added).await
}

async fn remove_cardholder(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, person_id)): Path<(i32, i32)>,
) -> Result<Response, WebError> {
    let removed = corg.remove_cardholder(id, person_id).await;
    after_membership_change(&corg, session, removed).await
}

async fn purchases_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let purchases = corg.purchases().await?;
    let purchases = purchases
        .into_iter()
        .map(|purchase| PurchaseRow {
            id: purchase.id,
            purchased_on: purchase.purchased_on,
            bought: bought(purchase.warehouse, purchase.order_number),
            membership: purchase.membership.name,
            total: money::dollars(purchase.total_cents),
            needs_review: purchase.needs_review,
        })
        .collect();
    let template = PurchasesPage {
        shell: Shell::of(&session.person),
        purchases,
    };
    Ok(page(StatusCode::OK, template))
}

async fn new_purchase_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let entered = Entered::default().with_empty_lines();
    let name = Shell::of(&session.person);
    purchase_form(&corg, name, &FormFor::NewPurchase, entered, None).await
}

async fn record_purchase(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    save_purchase(&corg, session, FormFor::NewPurchase, fields).await
}

async fn new_online_order_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let entered = Entered::default().with_empty_lines();
    let name = Shell::of(&session.person);
    purchase_form(&corg, name, &FormFor::NewOnlineOrder, entered, None).await
}

async fn record_online_order(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    save_purchase(&corg, session, FormFor::NewOnlineOrder, fields).await
}

async fn purchase_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    show_purchase(&corg, Shell::of(&session.person), id, StatusCode::OK, None).await
}

/// The page of a purchase, with what was wrong with a change to it or with a
/// file sent to attach to it.
pub(super) async fn show_purchase(
    corg: &Corg,
    shell: Shell,
    id: i32,
    status: StatusCode,
    error: Option<String>,
) -> Result<Response, WebError> {
    let purchase = corg.purchase(id).await?;
    let documents = document_rows(
        corg.purchase_documents(id).await?,
        purchase.read_from_document_id,
    );
    let can_read_again = purchase.read_from_document_id.is_some();
    let lines = purchase
        .lines
        .into_iter()
        .map(|line| {
            let progress = line.progress.unwrap_or_default();
            LineRow {
                id: line.id,
                item_number: line.product.item_number,
                product_id: line.product.id,
                product_name: line.product.name,
                is_service: line.product.is_service,
                category: line
                    .product
                    .category
                    .map_or_else(String::new, |category| category.name),
                quantity: line.quantity,
                price: money::dollars(line.price_cents),
                discount: discount(line.discount_cents),
                price_paid: money::dollars(line.price_paid_cents),
                price_adjustments_total: match line.price_adjustments.is_empty() {
                    true => String::new(),
                    false => money::dollars(
                        i64::try_from(line.price_adjustments_cents).unwrap_or(i64::MAX),
                    ),
                },
                price_adjustments: line
                    .price_adjustments
                    .into_iter()
                    .map(|adjustment| PriceAdjustmentRow {
                        id: adjustment.id,
                        adjusted_on: adjustment.adjusted_on,
                        amount: money::dollars(adjustment.amount_cents),
                    })
                    .collect(),
                stages: stages(&progress, line.quantity),
                progress,
            }
        })
        .collect();
    let template = PurchasePage {
        shell,
        error,
        id: purchase.id,
        purchased_on: purchase.purchased_on,
        warehouse: purchase.warehouse,
        order_number: purchase.order_number,
        membership: purchase.membership.name,
        added_by: purchase.added_by,
        lines,
        shipping: money::dollars(purchase.shipping_cents.unwrap_or_default()),
        fees: money::dollars(purchase.fees_cents.unwrap_or_default()),
        order_discount: discount(purchase.order_discount_cents),
        tax: money::dollars(purchase.tax_cents),
        total: money::dollars(purchase.total_cents),
        review_photo: review_photo(purchase.needs_review, &documents),
        documents,
        can_read_again,
        max_document_megabytes: MAX_DOCUMENT_MEGABYTES,
        needs_review: purchase.needs_review,
        review_note: purchase.review_note,
    };
    Ok(page(status, template))
}

async fn change_progress(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
    Form(entered): Form<EnteredProgress>,
) -> Result<Response, WebError> {
    let changed = match entered.progress() {
        Ok(progress) => corg.change_progress(id, line_id, progress).await,
        Err(error) => Err(error),
    };
    match changed {
        Ok(_) => Ok(Redirect::to(&format!("/purchases/{id}")).into_response()),
        Err(Error::Invalid(message)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            show_purchase(&corg, Shell::of(&session.person), id, status, Some(message)).await
        }
        Err(error) => Err(error.into()),
    }
}

/// Goes back to the purchase after a change to it, or shows it with what
/// was wrong with the change.
async fn after_purchase_change(
    corg: &Corg,
    session: super::Session,
    id: i32,
    changed: Result<Purchase, Error>,
) -> Result<Response, WebError> {
    match changed {
        Ok(_) => Ok(Redirect::to(&format!("/purchases/{id}")).into_response()),
        Err(Error::Invalid(message)) => {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            show_purchase(corg, Shell::of(&session.person), id, status, Some(message)).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn record_price_adjustment(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, line_id)): Path<(i32, i32)>,
    Form(entered): Form<EnteredPriceAdjustment>,
) -> Result<Response, WebError> {
    let recorded = match entered.details() {
        Ok(details) => corg.record_price_adjustment(id, line_id, details).await,
        Err(error) => Err(error),
    };
    after_purchase_change(&corg, session, id, recorded).await
}

async fn correct_price_adjustment(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, line_id, adjustment_id)): Path<(i32, i32, i32)>,
    Form(entered): Form<EnteredPriceAdjustment>,
) -> Result<Response, WebError> {
    let corrected = match entered.details() {
        Ok(details) => {
            corg.correct_price_adjustment(id, line_id, adjustment_id, details)
                .await
        }
        Err(error) => Err(error),
    };
    after_purchase_change(&corg, session, id, corrected).await
}

async fn remove_price_adjustment(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path((id, line_id, adjustment_id)): Path<(i32, i32, i32)>,
) -> Result<Response, WebError> {
    let removed = corg
        .remove_price_adjustment(id, line_id, adjustment_id)
        .await;
    after_purchase_change(&corg, session, id, removed).await
}

async fn correct_purchase_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    let purchase = corg.purchase(id).await?;
    // Each kind of purchase has its own form.
    let form_for = match purchase.kind {
        Kind::Warehouse => FormFor::Correction(id),
        Kind::Online => FormFor::OnlineOrderCorrection(id),
    };
    let entered = Entered::from_purchase(&purchase).with_empty_lines();
    purchase_form(&corg, Shell::of(&session.person), &form_for, entered, None).await
}

async fn correct_online_order(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    save_purchase(&corg, session, FormFor::OnlineOrderCorrection(id), fields).await
}

async fn correct_purchase(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    save_purchase(&corg, session, FormFor::Correction(id), fields).await
}
