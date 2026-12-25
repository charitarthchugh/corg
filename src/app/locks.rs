//! Row locks. Whoever changes what can be returned on a purchase, what a
//! return says, or who is on a membership, first makes its transaction the
//! only one doing so.
//!
//! The lock is an update that changes nothing, which both databases
//! understand. It must be the transaction's first statement: later, SQLite
//! can deadlock and Postgres no longer serialises.

use sea_orm::{
    ConnectionTrait,
    prelude::*,
    sea_query::{Query, SimpleExpr},
};

use super::Error;
use crate::db::{membership, purchase, purchase_line, returns};

/// Makes this transaction the only one that matches return lines to a
/// purchase, corrects it, adjusts its prices, deletes or restores it, until
/// it ends. False if there is no such purchase.
pub(super) async fn lock_purchase(db: &impl ConnectionTrait, id: i32) -> Result<bool, Error> {
    Ok(lock_purchases(db, purchase::Column::Id.eq(id)).await? > 0)
}

/// [`lock_purchase`] for the purchases that these purchase lines are on.
/// Gives how many purchases that is.
pub(super) async fn lock_purchases_of_lines(
    db: &impl ConnectionTrait,
    line_ids: impl IntoIterator<Item = i32>,
) -> Result<u64, Error> {
    let purchases_of_lines = Query::select()
        .column(purchase_line::Column::PurchaseId)
        .from(purchase_line::Entity)
        .and_where(purchase_line::Column::Id.is_in(line_ids))
        .to_owned();
    lock_purchases(db, purchase::Column::Id.in_subquery(purchases_of_lines)).await
}

async fn lock_purchases(db: &impl ConnectionTrait, which: SimpleExpr) -> Result<u64, Error> {
    let locked = purchase::Entity::update_many()
        .col_expr(
            purchase::Column::TotalCents,
            Expr::col(purchase::Column::TotalCents),
        )
        .filter(which)
        .exec(db)
        .await?;
    Ok(locked.rows_affected)
}

/// Makes this transaction the only one that corrects, deletes or restores
/// a return, until it ends. False if there is no such return.
pub(super) async fn lock_return(db: &impl ConnectionTrait, id: i32) -> Result<bool, Error> {
    let locked = returns::Entity::update_many()
        .col_expr(
            returns::Column::RefundTotalCents,
            Expr::col(returns::Column::RefundTotalCents),
        )
        .filter(returns::Column::Id.eq(id))
        .exec(db)
        .await?;
    Ok(locked.rows_affected > 0)
}

/// Makes this transaction the only one that puts a Cardholder on a
/// membership or takes one off, until it ends. False if there is no such
/// membership.
pub(super) async fn lock_membership(db: &impl ConnectionTrait, id: i32) -> Result<bool, Error> {
    let locked = membership::Entity::update_many()
        .col_expr(
            membership::Column::Name,
            Expr::col(membership::Column::Name),
        )
        .filter(membership::Column::Id.eq(id))
        .exec(db)
        .await?;
    Ok(locked.rows_affected > 0)
}
