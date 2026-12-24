use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, State},
    response::{IntoResponse, Redirect, Response},
    routing::post,
};
use serde::Deserialize;

use super::{Shell, SignedIn, WebError, page, purchases::show_purchase, returns::show_return};
use crate::{
    app::{Corg, Error},
    http::AppState,
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/purchases/{id}/read-again", post(read_purchase_again))
        .route("/returns/{id}/read-again", post(read_return_again))
}

/// Says what will go when a purchase or return is read again, and asks
/// the person to accept it.
#[derive(Template)]
#[template(path = "read_again.html")]
struct ReadAgainPage {
    shell: Shell,
    /// "purchase" or "return".
    what: &'static str,
    /// The same as a title has it.
    titled: &'static str,
    /// The page of the purchase or return.
    path: String,
    confirmed_matches: usize,
    /// Only counted for a purchase.
    matches_of_returns_in_trash: Option<usize>,
    /// Only counted for a return.
    matches_of_purchases_in_trash: Option<usize>,
    /// Only a purchase has Price Adjustments.
    price_adjustments: Option<usize>,
}

#[derive(Deserialize)]
struct Accept {
    /// Sent by the page that said what will go.
    #[serde(default)]
    accept: bool,
}

/// What a page shows once Corg was asked to read again.
enum Answer {
    /// The page of what was read again.
    Open(Response),
    /// Why Corg did not read again, to say on the page of the purchase
    /// or return.
    Refused(Shell, Error),
}

/// Opens what was read again, or says what will go first.
fn after_reading_again<T>(
    shell: Shell,
    path: String,
    read: Result<T, Error>,
) -> Result<Answer, WebError> {
    match read {
        Ok(_) => Ok(Answer::Open(Redirect::to(&path).into_response())),
        Err(
            error @ Error::ReadAgainNotAccepted {
                what,
                confirmed_matches,
                matches_of_returns_in_trash,
                matches_of_purchases_in_trash,
                price_adjustments,
            },
        ) => {
            let (status, _) = crate::http::describe(&error);
            let template = ReadAgainPage {
                shell,
                what,
                titled: match price_adjustments {
                    Some(_) => "Purchase",
                    None => "Return",
                },
                path,
                confirmed_matches,
                matches_of_returns_in_trash,
                matches_of_purchases_in_trash,
                price_adjustments,
            };
            Ok(Answer::Open(page(status, template)))
        }
        Err(error @ (Error::NotReadAgain(_) | Error::NoDocumentToReadAgain(_))) => {
            Ok(Answer::Refused(shell, error))
        }
        Err(error) => Err(error.into()),
    }
}

async fn read_purchase_again(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(Accept { accept }): Form<Accept>,
) -> Result<Response, WebError> {
    let shell = Shell::of(&session.person);
    let read = corg.read_purchase_again(id, accept).await;
    match after_reading_again(shell, format!("/purchases/{id}"), read)? {
        Answer::Open(response) => Ok(response),
        Answer::Refused(shell, error) => {
            let (status, message) = crate::http::describe(&error);
            show_purchase(&corg, shell, id, status, Some(message)).await
        }
    }
}

async fn read_return_again(
    State(corg): State<Corg>,
    SignedIn(session): SignedIn,
    Path(id): Path<i32>,
    Form(Accept { accept }): Form<Accept>,
) -> Result<Response, WebError> {
    let shell = Shell::of(&session.person);
    let read = corg.read_return_again(id, accept).await;
    match after_reading_again(shell, format!("/returns/{id}"), read)? {
        Answer::Open(response) => Ok(response),
        Answer::Refused(shell, error) => {
            let (status, message) = crate::http::describe(&error);
            show_return(&corg, shell, id, status, Some(message)).await
        }
    }
}
