use sea_orm::{ActiveValue::Set, QueryOrder, prelude::*};

use super::{Corg, Error};
use crate::db::membership;

/// What a person enters about a Costco membership.
#[derive(serde::Deserialize)]
pub struct MembershipDetails {
    pub name: String,
}

impl MembershipDetails {
    fn checked_name(&self) -> Result<String, Error> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(Error::Invalid(
                "Enter a name for the membership.".to_owned(),
            ));
        }
        Ok(name.to_owned())
    }
}

impl Corg {
    /// The household's Costco memberships, in the order they were added.
    pub async fn memberships(&self) -> Result<Vec<membership::Model>, Error> {
        Ok(membership::Entity::find()
            .order_by_asc(membership::Column::Id)
            .all(&self.db)
            .await?)
    }

    pub async fn add_membership(
        &self,
        details: MembershipDetails,
    ) -> Result<membership::Model, Error> {
        let membership = membership::ActiveModel {
            name: Set(details.checked_name()?),
            ..Default::default()
        };
        Ok(membership.insert(&self.db).await?)
    }

    pub async fn rename_membership(
        &self,
        id: i32,
        details: MembershipDetails,
    ) -> Result<membership::Model, Error> {
        let name = details.checked_name()?;
        let membership = membership::Entity::find_by_id(id)
            .one(&self.db)
            .await?
            .ok_or(Error::NotFound("membership"))?;
        let mut membership: membership::ActiveModel = membership.into();
        membership.name = Set(name);
        Ok(membership.update(&self.db).await?)
    }
}
