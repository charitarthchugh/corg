use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;

use super::{Session, SignedIn, WebError, page};
use crate::{
    app::{
        Corg, Error,
        products::{CategoryDetails, ProductChanges},
    },
    db::category,
    http::AppState,
    money,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/categories", get(categories_page).post(add_category))
        .route("/categories/{id}", post(rename_category))
        .route("/products/{id}", get(product_page).post(change_product))
}

#[derive(Template)]
#[template(path = "categories.html")]
struct CategoriesPage {
    signed_in_as: String,
    error: Option<String>,
    categories: Vec<category::Model>,
}

#[derive(Template)]
#[template(path = "product.html")]
struct ProductPage {
    signed_in_as: String,
    error: Option<String>,
    id: i32,
    name: String,
    receipt_name: String,
    item_number: String,
    /// The name in the form: what a person typed, or what is recorded.
    entered_name: String,
    categories: Vec<CategoryChoice>,
    is_service: bool,
    lines: Vec<ProductLineRow>,
}

struct CategoryChoice {
    id: i32,
    name: String,
    chosen: bool,
}

struct ProductLineRow {
    purchase_id: i32,
    purchased_on: String,
    /// The warehouse, or the order number of an Online Order.
    bought: String,
    quantity: i32,
    price: String,
    price_paid: String,
}

/// The product form as the browser sent it.
#[derive(Deserialize)]
struct ProductForm {
    name: String,
    /// Empty for no category.
    #[serde(default)]
    category_id: String,
    /// Sent only when the box is ticked.
    #[serde(default)]
    is_service: Option<String>,
}

impl ProductForm {
    fn category_id(&self) -> Result<Option<i32>, Error> {
        match self.category_id.trim() {
            "" => Ok(None),
            id => id.parse().map(Some).map_err(|_| {
                Error::Invalid("Choose one of the household's categories.".to_owned())
            }),
        }
    }
}

async fn categories_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
) -> Result<Response, WebError> {
    let template = CategoriesPage {
        signed_in_as: session.person.name,
        error: None,
        categories: corg.categories().await?,
    };
    Ok(page(StatusCode::OK, template))
}

/// Goes back to the categories, or shows them with what was wrong.
async fn after_category_change(
    corg: &Corg,
    session: Session,
    changed: Result<category::Model, Error>,
) -> Result<Response, WebError> {
    match changed {
        Ok(_) => Ok(Redirect::to("/categories").into_response()),
        Err(Error::Invalid(message)) => {
            let template = CategoriesPage {
                signed_in_as: session.person.name,
                error: Some(message),
                categories: corg.categories().await?,
            };
            Ok(page(StatusCode::UNPROCESSABLE_ENTITY, template))
        }
        Err(error) => Err(error.into()),
    }
}

async fn add_category(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Form(details): Form<CategoryDetails>,
) -> Result<Response, WebError> {
    let added = corg.add_category(details).await;
    after_category_change(&corg, session, added).await
}

async fn rename_category(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(details): Form<CategoryDetails>,
) -> Result<Response, WebError> {
    let renamed = corg.rename_category(id, details).await;
    after_category_change(&corg, session, renamed).await
}

/// Shows a product, with what a person entered and what was wrong with it
/// if their change was refused.
async fn show_product(
    corg: &Corg,
    session: Session,
    id: i32,
    refused: Option<(ProductForm, String)>,
) -> Result<Response, WebError> {
    let history = corg.product(id).await?;
    let product = history.product;
    let recorded_category = product.category.map(|category| category.id);
    let (status, error, entered_name, category_id, is_service) = match refused {
        Some((form, message)) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some(message),
            form.name.clone(),
            form.category_id().unwrap_or(recorded_category),
            form.is_service.is_some(),
        ),
        None => (
            StatusCode::OK,
            None,
            product.name.clone(),
            recorded_category,
            product.is_service,
        ),
    };
    let categories = corg.categories().await?;
    let categories = categories
        .into_iter()
        .map(|category| CategoryChoice {
            chosen: category_id == Some(category.id),
            id: category.id,
            name: category.name,
        })
        .collect();
    let lines = history
        .purchase_lines
        .into_iter()
        .map(|line| ProductLineRow {
            purchase_id: line.purchase.id,
            purchased_on: line.purchase.purchased_on,
            bought: super::purchases::bought(line.purchase.warehouse, line.purchase.order_number),
            quantity: line.quantity,
            price: money::dollars(line.price_cents),
            price_paid: money::dollars(line.price_paid_cents),
        })
        .collect();
    let template = ProductPage {
        signed_in_as: session.person.name,
        error,
        id,
        name: product.name,
        receipt_name: product.receipt_name,
        item_number: product.item_number,
        entered_name,
        categories,
        is_service,
        lines,
    };
    Ok(page(status, template))
}

async fn product_page(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
) -> Result<Response, WebError> {
    show_product(&corg, session, id, None).await
}

async fn change_product(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(form): Form<ProductForm>,
) -> Result<Response, WebError> {
    let changed = match form.category_id() {
        Ok(category_id) => {
            let changes = ProductChanges {
                name: Some(form.name.clone()),
                category_id: Some(category_id),
                is_service: Some(form.is_service.is_some()),
            };
            corg.change_product(id, changes).await
        }
        Err(error) => Err(error),
    };
    match changed {
        Ok(_) => Ok(Redirect::to(&format!("/products/{id}")).into_response()),
        Err(Error::Invalid(message)) => {
            show_product(&corg, session, id, Some((form, message))).await
        }
        Err(error) => Err(error.into()),
    }
}
