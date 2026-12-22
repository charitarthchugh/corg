use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};

use super::{SignedIn, WebError, page};
use crate::{
    app::{
        Corg, Error,
        memberships::MembershipDetails,
        purchases::{Purchase, PurchaseLineDetails, WarehousePurchaseDetails},
    },
    db::membership,
    http::AppState,
    money,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/memberships", get(memberships_page).post(add_membership))
        .route("/memberships/{id}", post(rename_membership))
        .route("/purchases", get(purchases_page).post(record_purchase))
        .route("/purchases/new", get(new_purchase_page))
        .route("/purchases/{id}", get(purchase_page).post(correct_purchase))
        .route("/purchases/{id}/edit", get(correct_purchase_page))
}

/// The form fields as the browser sent them, in the order of the page.
type Fields = Vec<(String, String)>;

/// How many empty lines a purchase form offers, and how many "More lines" adds.
const EMPTY_LINES: usize = 5;

#[derive(Template)]
#[template(path = "memberships.html")]
struct MembershipsPage {
    signed_in_as: String,
    error: Option<String>,
    memberships: Vec<membership::Model>,
}

#[derive(Template)]
#[template(path = "purchases.html")]
struct PurchasesPage {
    signed_in_as: String,
    purchases: Vec<PurchaseRow>,
}

struct PurchaseRow {
    id: i32,
    purchased_on: String,
    warehouse: String,
    membership: String,
    total: String,
}

#[derive(Template)]
#[template(path = "purchase.html")]
struct PurchasePage {
    signed_in_as: String,
    id: i32,
    purchased_on: String,
    warehouse: String,
    membership: String,
    added_by: Option<String>,
    lines: Vec<LineRow>,
    /// Empty for a purchase without an order-wide discount.
    order_discount: String,
    tax: String,
    total: String,
}

struct LineRow {
    item_number: String,
    product_id: i32,
    product_name: String,
    is_service: bool,
    /// Empty for a product without a category.
    category: String,
    quantity: i32,
    price: String,
    /// Empty for a line without a discount.
    discount: String,
    price_paid: String,
}

#[derive(Template)]
#[template(path = "purchase_form.html")]
struct PurchaseFormPage {
    signed_in_as: String,
    error: Option<String>,
    heading: &'static str,
    button: &'static str,
    action: String,
    memberships: Vec<MembershipChoice>,
    entered: Entered,
}

struct MembershipChoice {
    id: i32,
    name: String,
    chosen: bool,
}

/// What a purchase form holds: what a person typed, or what is recorded.
#[derive(Default)]
struct Entered {
    purchased_on: String,
    warehouse: String,
    membership_id: String,
    lines: Vec<EnteredLine>,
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

/// A discount as a form or page holds it: nothing when there is none.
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
            warehouse: purchase.warehouse.clone(),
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
        let invalid = |message: String| Error::Invalid(message);
        let membership_id = self
            .membership_id
            .parse()
            .map_err(|_| invalid("Choose one of the household's memberships.".to_owned()))?;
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
                "" => 1,
                quantity => quantity.parse().map_err(|_| {
                    invalid(format!(
                        "Enter the quantity of item {item_number} as a whole number."
                    ))
                })?,
            };
            let price_cents = money::cents(&line.price).ok_or_else(|| {
                invalid(format!(
                    "Enter the price of item {item_number} in dollars and cents, like 12.99."
                ))
            })?;
            let discount_cents = match line.discount.trim() {
                "" => 0,
                discount => money::cents(discount).ok_or_else(|| {
                    invalid(format!(
                        "Enter the discount on item {item_number} in dollars and cents, like 4.00."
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
        let order_discount_cents = match self.order_discount.trim() {
            "" => 0,
            discount => money::cents(discount).ok_or_else(|| {
                invalid(
                    "Enter the order-wide discount in dollars and cents, like 10.00.".to_owned(),
                )
            })?,
        };
        let tax_cents = match self.tax.trim() {
            "" => 0,
            tax => money::cents(tax).ok_or_else(|| {
                invalid("Enter the tax in dollars and cents, like 2.05.".to_owned())
            })?,
        };
        let total_cents = money::cents(&self.total).ok_or_else(|| {
            invalid("Enter the total in dollars and cents, like 56.02.".to_owned())
        })?;
        Ok(WarehousePurchaseDetails {
            purchased_on: self.purchased_on.clone(),
            warehouse: self.warehouse.clone(),
            membership_id,
            lines,
            order_discount_cents,
            tax_cents,
            total_cents,
        })
    }
}

/// Which purchase a form is for.
enum FormFor {
    NewPurchase,
    Correction(i32),
}

async fn purchase_form(
    corg: &Corg,
    signed_in_as: String,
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
    let (heading, button, action) = match form_for {
        FormFor::NewPurchase => (
            "Record a Warehouse Purchase",
            "Record purchase",
            "/purchases".to_owned(),
        ),
        FormFor::Correction(id) => (
            "Correct a Warehouse Purchase",
            "Save corrections",
            format!("/purchases/{id}"),
        ),
    };
    let status = match error {
        Some(_) => StatusCode::UNPROCESSABLE_ENTITY,
        None => StatusCode::OK,
    };
    let template = PurchaseFormPage {
        signed_in_as,
        error,
        heading,
        button,
        action,
        memberships,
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
    let signed_in_as = session.person.name.clone();
    if more_lines {
        let entered = entered.with_empty_lines();
        return purchase_form(corg, signed_in_as, &form_for, entered, None).await;
    }
    let saved = match (entered.details(), &form_for) {
        (Err(error), _) => Err(error),
        (Ok(details), FormFor::NewPurchase) => {
            corg.record_warehouse_purchase(&session.person, details)
                .await
        }
        (Ok(details), FormFor::Correction(id)) => corg.correct_purchase(*id, details).await,
    };
    match saved {
        Ok(purchase) => Ok(Redirect::to(&format!("/purchases/{}", purchase.id)).into_response()),
        Err(Error::Invalid(message)) => {
            purchase_form(corg, signed_in_as, &form_for, entered, Some(message)).await
        }
        Err(error) => Err(error.into()),
    }
}

async fn memberships_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let template = MembershipsPage {
        signed_in_as: session.person.name,
        error: None,
        memberships: corg.memberships().await?,
    };
    Ok(page(StatusCode::OK, template))
}

/// Goes back to the memberships, or shows them with what was wrong.
async fn after_membership_change(
    corg: &Corg,
    session: super::Session,
    changed: Result<membership::Model, Error>,
) -> Result<Response, WebError> {
    match changed {
        Ok(_) => Ok(Redirect::to("/memberships").into_response()),
        Err(Error::Invalid(message)) => {
            let template = MembershipsPage {
                signed_in_as: session.person.name,
                error: Some(message),
                memberships: corg.memberships().await?,
            };
            Ok(page(StatusCode::UNPROCESSABLE_ENTITY, template))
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
            warehouse: purchase.warehouse,
            membership: purchase.membership.name,
            total: money::dollars(purchase.total_cents),
        })
        .collect();
    let template = PurchasesPage {
        signed_in_as: session.person.name,
        purchases,
    };
    Ok(page(StatusCode::OK, template))
}

async fn new_purchase_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let entered = Entered::default().with_empty_lines();
    let name = session.person.name;
    purchase_form(&corg, name, &FormFor::NewPurchase, entered, None).await
}

async fn record_purchase(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    save_purchase(&corg, session, FormFor::NewPurchase, fields).await
}

async fn purchase_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    let purchase = corg.purchase(id).await?;
    let lines = purchase
        .lines
        .into_iter()
        .map(|line| LineRow {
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
        })
        .collect();
    let template = PurchasePage {
        signed_in_as: session.person.name,
        id: purchase.id,
        purchased_on: purchase.purchased_on,
        warehouse: purchase.warehouse,
        membership: purchase.membership.name,
        added_by: purchase.added_by,
        lines,
        order_discount: discount(purchase.order_discount_cents),
        tax: money::dollars(purchase.tax_cents),
        total: money::dollars(purchase.total_cents),
    };
    Ok(page(StatusCode::OK, template))
}

async fn correct_purchase_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    let purchase = corg.purchase(id).await?;
    let entered = Entered::from_purchase(&purchase).with_empty_lines();
    let name = session.person.name;
    purchase_form(&corg, name, &FormFor::Correction(id), entered, None).await
}

async fn correct_purchase(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(fields): Form<Fields>,
) -> Result<Response, WebError> {
    save_purchase(&corg, session, FormFor::Correction(id), fields).await
}
