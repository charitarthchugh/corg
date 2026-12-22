use std::{
    env,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, TimeDelta, Utc};
use corg::{app::Corg, clock::Clock, db, http};
use reqwest::{Client, RequestBuilder, Response};
use sea_orm::{ConnectionTrait, Database};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpListener;

pub const NAME: &str = "Robin";
pub const PASSWORD: &str = "correct horse battery";

/// A running Corg with its own empty database: SQLite, or Postgres when
/// `CORG_TEST_POSTGRES_URL` is set.
pub struct Installation {
    url: String,
    clock: Arc<TestClock>,
    pub data: TempDir,
}

impl Installation {
    pub async fn new() -> Self {
        let data = TempDir::new().unwrap();
        let database_url = match env::var("CORG_TEST_POSTGRES_URL") {
            Ok(server) => create_postgres_database(&server).await,
            Err(_) => format!("sqlite://{}/corg.db?mode=rwc", data.path().display()),
        };
        let clock = Arc::new(TestClock::new());
        let db = db::connect(&database_url).await.unwrap();
        let corg = Corg::new(db, clock.clone(), &data.path().join("documents"));
        let router = http::router(corg, false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { url, clock, data }
    }

    /// An installation whose Owner is [`NAME`] with [`PASSWORD`].
    pub async fn with_owner() -> Self {
        let installation = Self::new().await;
        let response = installation.visitor().set_up(NAME, PASSWORD).await;
        assert_eq!(response.status(), 201);
        installation
    }

    /// The Owner of [`Self::with_owner`], signed in with their own browser.
    pub async fn owner(&self) -> Visitor {
        let owner = self.visitor();
        assert_eq!(owner.sign_in(NAME, PASSWORD).await.status(), 200);
        owner
    }

    /// A Member the Owner has added, signed in with their own browser.
    pub async fn member(&self, name: &str) -> Visitor {
        let added = self.owner().await.add_member(name, PASSWORD).await;
        assert_eq!(added.status(), 201);
        let member = self.visitor();
        assert_eq!(member.sign_in(name, PASSWORD).await.status(), 200);
        member
    }

    /// Someone with their own browser, not signed in.
    pub fn visitor(&self) -> Visitor {
        Visitor {
            url: self.url.clone(),
            client: Client::builder().cookie_store(true).build().unwrap(),
        }
    }

    pub fn pass(&self, time: TimeDelta) {
        *self.clock.0.lock().unwrap() += time;
    }
}

async fn create_postgres_database(server: &str) -> String {
    let name = format!("corg_test_{:032x}", rand::random::<u128>());
    let db = Database::connect(server).await.unwrap();
    db.execute_unprepared(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let (server, _) = server.rsplit_once('/').unwrap();
    format!("{server}/{name}")
}

struct TestClock(Mutex<DateTime<Utc>>);

impl TestClock {
    fn new() -> Self {
        Self(Mutex::new("2026-01-01T12:00:00Z".parse().unwrap()))
    }
}

impl Clock for TestClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }
}

pub struct Visitor {
    url: String,
    client: Client,
}

impl Visitor {
    pub fn get(&self, path: &str) -> RequestBuilder {
        self.client.get(format!("{}{path}", self.url))
    }

    pub fn post(&self, path: &str) -> RequestBuilder {
        self.client.post(format!("{}{path}", self.url))
    }

    pub fn put(&self, path: &str) -> RequestBuilder {
        self.client.put(format!("{}{path}", self.url))
    }

    pub fn patch(&self, path: &str) -> RequestBuilder {
        self.client.patch(format!("{}{path}", self.url))
    }

    pub fn delete(&self, path: &str) -> RequestBuilder {
        self.client.delete(format!("{}{path}", self.url))
    }

    pub async fn set_up(&self, name: &str, password: &str) -> Response {
        self.post("/api/setup")
            .json(&json!({ "name": name, "password": password }))
            .send()
            .await
            .unwrap()
    }

    pub async fn sign_in(&self, name: &str, password: &str) -> Response {
        self.post("/api/session")
            .json(&json!({ "name": name, "password": password }))
            .send()
            .await
            .unwrap()
    }

    /// Adds a membership and returns its id.
    pub async fn add_membership(&self, name: &str) -> i64 {
        let response = self
            .post("/api/memberships")
            .json(&json!({ "name": name }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201);
        response.json::<Value>().await.unwrap()["id"]
            .as_i64()
            .unwrap()
    }

    pub async fn add_member(&self, name: &str, password: &str) -> Response {
        self.post("/api/people")
            .json(&json!({ "name": name, "password": password }))
            .send()
            .await
            .unwrap()
    }

    pub async fn get_json(&self, path: &str) -> Value {
        let response = self.get(path).send().await.unwrap();
        response.error_for_status().unwrap().json().await.unwrap()
    }
}
