use std::collections::HashMap;

use sea_orm::{ActiveValue::Set, ConnectionTrait, DbErr, QueryOrder, SqlErr, prelude::*};
use serde::{Deserialize, Deserializer, Serialize};

use super::{Corg, Error, purchases::ProductHistory};
use crate::db::{category, product};

/// A product as people see it, wherever it appears.
#[derive(Clone, Serialize)]
pub struct Product {
    pub id: i32,
    pub item_number: String,
    pub name: String,
    /// The text first printed for the product on a receipt, kept when a
    /// person corrects the name.
    pub receipt_name: String,
    pub category: Option<category::Model>,
    pub is_service: bool,
}

/// What a person changes about a product. Whatever is left out stays as it is.
#[derive(Default, Deserialize, schemars::JsonSchema)]
pub struct ProductChanges {
    /// A new name for the product.
    #[serde(default)]
    pub name: Option<String>,
    /// The category to put the product in. `null` takes the product out
    /// of its category.
    #[serde(default, deserialize_with = "given")]
    pub category_id: Option<Option<i32>>,
    /// Whether the product is a Service: something that cannot be kept or
    /// returned, such as fuel.
    #[serde(default)]
    pub is_service: Option<bool>,
}

/// What a person enters about a category.
#[derive(Deserialize, schemars::JsonSchema)]
pub struct CategoryDetails {
    /// The name of the category, such as Food.
    pub name: String,
}

impl CategoryDetails {
    fn checked_name(&self) -> Result<String, Error> {
        let name = self.name.trim();
        if name.is_empty() {
            return invalid("Enter a name for the category.");
        }
        Ok(name.to_owned())
    }
}

fn invalid<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Invalid(message.into()))
}

/// Says that a category's name is taken, if that is why it was not saved.
fn name_taken(name: &str) -> impl FnOnce(DbErr) -> Error {
    move |error| match error.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => {
            Error::Invalid(format!("There is already a category called {name}."))
        }
        _ => Error::Database(error),
    }
}

/// Tells a field given as `null` from one left out.
fn given<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<i32>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

impl Corg {
    /// The categories a product can have, by name.
    pub async fn categories(&self) -> Result<Vec<category::Model>, Error> {
        Ok(category::Entity::find()
            .order_by_asc(category::Column::Name)
            .order_by_asc(category::Column::Id)
            .all(&self.db)
            .await?)
    }

    pub async fn add_category(&self, details: CategoryDetails) -> Result<category::Model, Error> {
        let name = details.checked_name()?;
        let category = category::ActiveModel {
            name: Set(name.clone()),
            ..Default::default()
        };
        category.insert(&self.db).await.map_err(name_taken(&name))
    }

    /// Renames a category, for every product in it.
    pub async fn rename_category(
        &self,
        id: i32,
        details: CategoryDetails,
    ) -> Result<category::Model, Error> {
        let name = details.checked_name()?;
        let category = category::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("category"))?;
        let mut category: category::ActiveModel = category.into();
        category.name = Set(name.clone());
        category.update(&self.db).await.map_err(name_taken(&name))
    }

    /// Changes a product, and so every purchase line for it.
    pub async fn change_product(
        &self,
        id: i32,
        changes: ProductChanges,
    ) -> Result<ProductHistory, Error> {
        let product = product::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("product"))?;
        let mut product: product::ActiveModel = product.into();
        if let Some(name) = changes.name {
            let name = name.trim();
            if name.is_empty() {
                return invalid("Enter a name for the product.");
            }
            product.name = Set(name.to_owned());
        }
        if let Some(category_id) = changes.category_id {
            if let Some(id) = category_id
                && category::Entity::find_by_id(id)
                    .one(&self.db)
                    .await?
                    .is_none()
            {
                return invalid("Select one of the household's categories.");
            }
            product.category_id = Set(category_id);
        }
        if let Some(is_service) = changes.is_service {
            product.is_service = Set(is_service);
        }
        product.update(&self.db).await?;
        self.product(id).await
    }
}

/// The products as people see them, by id.
pub(super) async fn described(
    db: &impl ConnectionTrait,
    products: Vec<product::Model>,
) -> Result<HashMap<i32, Product>, Error> {
    let categories: HashMap<i32, category::Model> = category::Entity::find()
        .filter(
            category::Column::Id.is_in(products.iter().filter_map(|product| product.category_id)),
        )
        .all(db)
        .await?
        .into_iter()
        .map(|category| (category.id, category))
        .collect();
    Ok(products
        .into_iter()
        .map(|product| {
            let category = product
                .category_id
                .and_then(|id| categories.get(&id).cloned());
            let product = Product {
                id: product.id,
                item_number: product.item_number,
                name: product.name,
                receipt_name: product.receipt_name,
                category,
                is_service: product.is_service,
            };
            (product.id, product)
        })
        .collect())
}
