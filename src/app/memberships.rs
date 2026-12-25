use std::collections::HashMap;

use sea_orm::{ActiveValue::Set, QueryOrder, TransactionTrait, prelude::*};

use super::{Corg, Error, locks::lock_membership};
use crate::db::{cardholder, membership, person};

/// What a person enters about a Costco membership.
#[derive(serde::Deserialize, schemars::JsonSchema)]
pub struct MembershipDetails {
    /// What the household calls the membership.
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

/// How many people Costco puts on one membership.
pub const MAX_CARDHOLDERS: usize = 2;

/// A Costco membership and the people in the household who are on it.
#[derive(Debug, serde::Serialize)]
pub struct Membership {
    pub id: i32,
    pub name: String,
    /// In the order the people were added to the household.
    pub cardholders: Vec<Cardholder>,
}

/// A person in the household, as a Cardholder or as someone who can
/// become one.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Cardholder {
    /// The person's id.
    pub id: i32,
    pub name: String,
}

impl From<person::Model> for Cardholder {
    fn from(person: person::Model) -> Self {
        Self {
            id: person.id,
            name: person.name,
        }
    }
}

impl Membership {
    /// Whether the membership has as many Cardholders as it can.
    pub fn is_full(&self) -> bool {
        self.cardholders.len() >= MAX_CARDHOLDERS
    }

    /// Who of `household` can be put on the membership: nobody once it is
    /// full, and otherwise everyone who is not on it yet.
    pub fn can_be_put_on(&self, household: &[Cardholder]) -> Vec<Cardholder> {
        if self.is_full() {
            return Vec::new();
        }
        let not_on_it = household
            .iter()
            .filter(|person| !self.cardholders.contains(person));
        not_on_it.cloned().collect()
    }

    fn new(membership: membership::Model, cardholders: Vec<Cardholder>) -> Self {
        Self {
            id: membership.id,
            name: membership.name,
            cardholders,
        }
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

    /// The household's Costco memberships with the Cardholders on each, in
    /// the order the memberships were added.
    pub async fn memberships_with_cardholders(&self) -> Result<Vec<Membership>, Error> {
        let transaction = self.db.begin().await?;
        let memberships = membership::Entity::find()
            .order_by_asc(membership::Column::Id)
            .all(&transaction)
            .await?;
        let on_memberships = cardholder::Entity::find()
            .find_also_related(person::Entity)
            .order_by_asc(cardholder::Column::PersonId)
            .all(&transaction)
            .await?;
        transaction.commit().await?;
        let mut cardholders: HashMap<i32, Vec<Cardholder>> = HashMap::new();
        for (on_membership, person) in on_memberships {
            if let Some(person) = person {
                let of_membership = cardholders.entry(on_membership.membership_id);
                of_membership.or_default().push(person.into());
            }
        }
        let with_cardholders = memberships.into_iter().map(|membership| {
            let cardholders = cardholders.remove(&membership.id).unwrap_or_default();
            Membership::new(membership, cardholders)
        });
        Ok(with_cardholders.collect())
    }

    /// Everyone in the household, in the order they were added, for anyone
    /// in it to choose a Cardholder from.
    pub async fn people_for_memberships(&self) -> Result<Vec<Cardholder>, Error> {
        let people = person::Entity::find()
            .order_by_asc(person::Column::Id)
            .all(&self.db)
            .await?;
        Ok(people.into_iter().map(Into::into).collect())
    }

    pub async fn add_membership(&self, details: MembershipDetails) -> Result<Membership, Error> {
        let membership = membership::ActiveModel {
            name: Set(details.checked_name()?),
            ..Default::default()
        };
        let membership = membership.insert(&self.db).await?;
        Ok(Membership::new(membership, Vec::new()))
    }

    pub async fn rename_membership(
        &self,
        id: i32,
        details: MembershipDetails,
    ) -> Result<Membership, Error> {
        let name = details.checked_name()?;
        let transaction = self.db.begin().await?;
        let renamed = membership::Entity::update_many()
            .col_expr(membership::Column::Name, Expr::value(name))
            .filter(membership::Column::Id.eq(id))
            .exec(&transaction)
            .await?;
        if renamed.rows_affected == 0 {
            return Err(Error::NotFound("membership"));
        }
        let membership = load_membership(&transaction, id).await?;
        transaction.commit().await?;
        Ok(membership)
    }

    /// Puts a person in the household on a membership as a Cardholder.
    /// Changes nothing if they are on it already.
    pub async fn add_cardholder(
        &self,
        membership_id: i32,
        person_id: i32,
    ) -> Result<Membership, Error> {
        let transaction = self.db.begin().await?;
        if !lock_membership(&transaction, membership_id).await? {
            return Err(Error::NotFound("membership"));
        }
        let person = person::Entity::find_by_id(person_id)
            .one(&transaction)
            .await?;
        if person.is_none() {
            return Err(Error::NoSuchPerson);
        }
        let membership = load_membership(&transaction, membership_id).await?;
        if membership.cardholders.iter().any(|on| on.id == person_id) {
            return Ok(membership);
        }
        if membership.is_full() {
            return Err(Error::MembershipFull);
        }
        cardholder::ActiveModel {
            membership_id: Set(membership_id),
            person_id: Set(person_id),
        }
        .insert(&transaction)
        .await?;
        let membership = load_membership(&transaction, membership_id).await?;
        transaction.commit().await?;
        Ok(membership)
    }
}

impl Corg {
    /// Takes a Cardholder off a membership. Changes nothing if the person
    /// is not on it.
    pub async fn remove_cardholder(&self, membership_id: i32, person_id: i32) -> Result<(), Error> {
        let transaction = self.db.begin().await?;
        if !lock_membership(&transaction, membership_id).await? {
            return Err(Error::NotFound("membership"));
        }
        cardholder::Entity::delete_by_id((membership_id, person_id))
            .exec(&transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }
}

/// A membership with its Cardholders, as `db` sees them.
async fn load_membership(db: &impl ConnectionTrait, id: i32) -> Result<Membership, Error> {
    let membership = membership::Entity::find_by_id(id)
        .one(db)
        .await?
        .ok_or(Error::NotFound("membership"))?;
    let cardholders = person::Entity::find()
        .inner_join(cardholder::Entity)
        .filter(cardholder::Column::MembershipId.eq(id))
        .order_by_asc(person::Column::Id)
        .all(db)
        .await?;
    let cardholders = cardholders.into_iter().map(Into::into).collect();
    Ok(Membership::new(membership, cardholders))
}
