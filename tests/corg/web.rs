//! A smoke test of the pages. The rules behind them are tested through the API.

use reqwest::Response;
use scraper::{Html, Selector};

use crate::support::{Installation, NAME, PASSWORD, Visitor};

#[tokio::test]
async fn a_new_installation_can_be_set_up_and_signed_in_to() {
    let installation = Installation::new().await;
    let owner = installation.visitor();

    let page = Page::open(&owner, "/").await;
    assert_eq!(page.path, "/setup");

    let page = page
        .submit(&owner, &[("name", NAME), ("password", PASSWORD)])
        .await;
    assert_eq!((page.status, page.path.as_str()), (200, "/"));
    assert!(page.text().contains("Signed in as Robin"));

    let page = page.submit(&owner, &[]).await;
    assert_eq!(page.path, "/sign-in");
    let page_after_signing_out = Page::open(&owner, "/").await;
    assert_eq!(page_after_signing_out.path, "/sign-in");

    let page = page
        .submit(&owner, &[("name", NAME), ("password", "wrong password")])
        .await;
    assert_eq!(page.status, 401);
    assert!(page.text().contains("The name or password is wrong."));

    let page = page
        .submit(&owner, &[("name", NAME), ("password", PASSWORD)])
        .await;
    assert_eq!((page.status, page.path.as_str()), (200, "/"));
}

#[tokio::test]
async fn the_setup_page_is_refused_once_there_is_an_owner() {
    let installation = Installation::new().await;
    let latecomer = installation.visitor();
    let page = Page::open(&latecomer, "/setup").await;
    installation.visitor().set_up(NAME, PASSWORD).await;

    let refusal = page
        .submit(&latecomer, &[("name", "Late"), ("password", PASSWORD)])
        .await;
    assert_eq!(refusal.status, 409);
    assert!(refusal.text().contains("Corg is already set up."));

    let page = Page::open(&latecomer, "/setup").await;
    assert_eq!(page.path, "/sign-in");
}

#[tokio::test]
async fn the_owner_can_manage_people_and_settings() {
    let installation = Installation::with_owner().await;
    let owner = installation.owner().await;

    let home = Page::open(&owner, "/").await;
    let people = home.follow(&owner, "People").await;
    let people = people
        .submit_to(
            &owner,
            "/people",
            &[("name", "Sam"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!((people.status, people.path.as_str()), (200, "/people"));
    assert!(people.text().contains("Sam (Member)"));
    assert!(people.text().contains("Robin (Owner)"));
    let sam = installation.visitor();
    assert_eq!(sam.sign_in("Sam", PASSWORD).await.status(), 200);
    assert!(!Page::open(&sam, "/").await.text().contains("People"));

    let taken = people
        .submit_to(
            &owner,
            "/people",
            &[("name", "Sam"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(taken.status, 409);
    assert!(taken.text().contains("Someone already has that name."));

    let people = people.submit_to(&owner, "/people/2/remove", &[]).await;
    assert_eq!((people.status, people.path.as_str()), (200, "/people"));
    assert!(!people.text().contains("Sam"));
    assert_eq!(Page::open(&sam, "/").await.path, "/sign-in");

    let settings = home.follow(&owner, "Settings").await;
    let settings = settings
        .submit_to(&owner, "/settings", &[("household_name", "The Lees")])
        .await;
    assert_eq!(
        (settings.status, settings.path.as_str()),
        (200, "/settings")
    );
    assert!(Page::open(&owner, "/").await.text().contains("The Lees"));
}

/// What a person sees in their browser.
struct Page {
    status: u16,
    path: String,
    html: Html,
}

impl Page {
    async fn open(visitor: &Visitor, path: &str) -> Self {
        Self::read(visitor.get(path).send().await.unwrap()).await
    }

    /// Opens the page that a link with this text leads to.
    async fn follow(&self, visitor: &Visitor, link: &str) -> Self {
        let links = Selector::parse("a[href]").unwrap();
        let mut links = self.html.select(&links);
        let found = links.find(|a| a.text().collect::<String>() == link);
        Self::open(visitor, found.expect("no link").attr("href").unwrap()).await
    }

    /// Fills in the page's only form and sends it.
    async fn submit(&self, visitor: &Visitor, fields: &[(&str, &str)]) -> Self {
        self.submit_form(visitor, "form[method=post]", fields).await
    }

    /// Fills in the form that goes to `action` and sends it.
    async fn submit_to(&self, visitor: &Visitor, action: &str, fields: &[(&str, &str)]) -> Self {
        let form = format!("form[method=post][action='{action}']");
        self.submit_form(visitor, &form, fields).await
    }

    async fn submit_form(&self, visitor: &Visitor, form: &str, fields: &[(&str, &str)]) -> Self {
        let form = Selector::parse(form).unwrap();
        let form = self.html.select(&form).next().expect("no form");
        for (name, _) in fields {
            let input = Selector::parse(&format!("input[name={name}]")).unwrap();
            assert!(form.select(&input).next().is_some(), "no field {name}");
        }
        let action = form.attr("action").unwrap();
        Self::read(visitor.post(action).form(fields).send().await.unwrap()).await
    }

    async fn read(response: Response) -> Self {
        Self {
            status: response.status().as_u16(),
            path: response.url().path().to_owned(),
            html: Html::parse_document(&response.text().await.unwrap()),
        }
    }

    fn text(&self) -> String {
        self.html.root_element().text().collect()
    }
}
