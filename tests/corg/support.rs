use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env,
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};

use chrono::{DateTime, TimeDelta, Utc};
use corg::{
    app::Corg,
    clock::Clock,
    db, http,
    photo_models::{
        BoxFuture, Download, ModelFile, ModelSet, ModelSource, PhotoModels, SourceError,
    },
    photo_reader::{PhotoReadError, PhotoReader, Point, TextLine},
};
use reqwest::{
    Client, RequestBuilder, Response,
    multipart::{Form, Part},
};
use scraper::{Html, Selector};
use sea_orm::{ConnectionTrait, Database, DatabaseBackend, DatabaseConnection, Statement};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::{
    net::TcpListener,
    sync::watch,
    time::{sleep, timeout},
};

pub const NAME: &str = "Robin";
pub const PASSWORD: &str = "correct horse battery";

/// A running Corg with its own empty database: SQLite, or Postgres when
/// `CORG_TEST_POSTGRES_URL` is set.
pub struct Installation {
    url: String,
    database: TestDatabase,
    clock: Arc<TestClock>,
    pub data: TempDir,
    /// Where this installation downloads the photo-reading models from.
    pub model_source: Arc<TestModelSource>,
    /// What reads this installation's photos, once the models are installed.
    pub photo_reader: Arc<TestPhotoReader>,
    /// The largest backup it restores, in bytes, if not Corg's own limit.
    max_restore_bytes: Option<u64>,
}

impl Installation {
    pub async fn new() -> Self {
        Self::on(env::var("CORG_TEST_POSTGRES_URL").ok().as_deref(), None).await
    }

    /// A new installation that restores a backup of at most this many bytes.
    pub async fn restoring_at_most(bytes: u64) -> Self {
        Self::on(
            env::var("CORG_TEST_POSTGRES_URL").ok().as_deref(),
            Some(bytes),
        )
        .await
    }

    /// A running Corg with its own empty SQLite database, whatever
    /// database the other installations of this test run use.
    pub async fn on_sqlite() -> Self {
        Self::on(None, None).await
    }

    async fn on(postgres_server: Option<&str>, max_restore_bytes: Option<u64>) -> Self {
        let data = TempDir::new().unwrap();
        let database = match postgres_server {
            Some(server) => TestDatabase::create_on_postgres(server).await,
            None => TestDatabase::sqlite_in(&data),
        };
        let clock = Arc::new(TestClock::new());
        let model_source = Arc::new(TestModelSource::new());
        let photo_reader = Arc::new(TestPhotoReader::default());
        Self::start(
            data,
            database,
            clock,
            model_source,
            photo_reader,
            max_restore_bytes,
        )
        .await
    }

    /// An installation on SQLite in the data folder of an older Corg, as
    /// [`data_of_an_older_corg`] gives it. When Corg does not start, this
    /// gives the folder back with what Corg said.
    pub async fn start_in(data: TempDir) -> Result<Self, (TempDir, String)> {
        let database = TestDatabase::sqlite_in(&data);
        let db = match db::connect(&database.url, data.path()).await {
            Ok(db) => db,
            Err(error) => return Err((data, error.to_string())),
        };
        let clock = Arc::new(TestClock::new());
        let model_source = Arc::new(TestModelSource::new());
        let photo_reader = Arc::new(TestPhotoReader::default());
        Ok(Self::serve(data, database, db, clock, model_source, photo_reader, None).await)
    }

    async fn start(
        data: TempDir,
        database: TestDatabase,
        clock: Arc<TestClock>,
        model_source: Arc<TestModelSource>,
        photo_reader: Arc<TestPhotoReader>,
        max_restore_bytes: Option<u64>,
    ) -> Self {
        let db = db::connect(&database.url, data.path()).await.unwrap();
        Self::serve(
            data,
            database,
            db,
            clock,
            model_source,
            photo_reader,
            max_restore_bytes,
        )
        .await
    }

    async fn serve(
        data: TempDir,
        database: TestDatabase,
        db: DatabaseConnection,
        clock: Arc<TestClock>,
        model_source: Arc<TestModelSource>,
        photo_reader: Arc<TestPhotoReader>,
        max_restore_bytes: Option<u64>,
    ) -> Self {
        let photo_models =
            PhotoModels::open(data.path(), test_model_set(), model_source.clone()).unwrap();
        let reader = photo_reader.clone();
        let mut corg = Corg::new(db, clock.clone(), photo_models, data.path()).with_photo_reader(
            Arc::new(move |_| Ok(reader.clone() as Arc<dyn PhotoReader>)),
        );
        if let Some(bytes) = max_restore_bytes {
            corg = corg.restoring_at_most(bytes);
        }
        // As when Corg starts.
        corg.remove_expired_from_trash().await.unwrap();
        corg.check_documents().await.unwrap();
        let router = http::router(corg, false);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self {
            url,
            database,
            clock,
            data,
            model_source,
            photo_reader,
            max_restore_bytes,
        }
    }

    /// The same installation after Corg has been stopped and started again,
    /// with its database and data folder as they were.
    pub async fn restart(self) -> Self {
        Self::start(
            self.data,
            self.database,
            self.clock,
            self.model_source,
            self.photo_reader,
            self.max_restore_bytes,
        )
        .await
    }

    /// Has the Owner download the photo-reading models, and waits until
    /// they are installed. Photos are then read by [`Self::photo_reader`].
    pub async fn set_up_photo_reading(&self) {
        let owner = self.owner().await;
        let started = owner.post("/api/photo-models/download").send().await;
        assert_eq!(started.unwrap().status(), 202);
        let installed = async {
            while owner.get_json("/api/photo-models").await["state"] != "installed" {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let waited = tokio::time::timeout(Duration::from_secs(10), installed).await;
        waited.expect("the models were never installed");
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

    /// Where the installation is reached.
    pub fn address(&self) -> &str {
        &self.url
    }

    /// Someone with their own browser, not signed in.
    pub fn visitor(&self) -> Visitor {
        // Corg's own downloads use HTTPS, which makes every client in this
        // build need a provider, even one that only speaks plain HTTP.
        #[expect(deprecated, reason = "the same provider as Corg itself")]
        let _ = rustls::crypto::ring::default_provider().install_default();
        Visitor {
            url: self.url.clone(),
            client: Client::builder().cookie_store(true).build().unwrap(),
        }
    }

    /// The tables of this installation's database, each with the names
    /// of its columns. This is for the test that every kind of record is
    /// in a backup, which cannot learn from Corg what Corg forgot.
    pub async fn tables(&self) -> BTreeMap<String, BTreeSet<String>> {
        let db = Database::connect(&self.database.url).await.unwrap();
        let columns = match db.get_database_backend() {
            DatabaseBackend::Postgres => {
                "SELECT table_name::text AS table_name, column_name::text AS column_name \
                 FROM information_schema.columns WHERE table_schema = 'public'"
            }
            _ => {
                "SELECT m.name AS table_name, p.name AS column_name \
                 FROM sqlite_master m JOIN pragma_table_info(m.name) p \
                 WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%'"
            }
        };
        let mut tables: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for row in db
            .query_all_raw(Statement::from_string(db.get_database_backend(), columns))
            .await
            .unwrap()
        {
            let table: String = row.try_get("", "table_name").unwrap();
            let column: String = row.try_get("", "column_name").unwrap();
            tables.entry(table).or_default().insert(column);
        }
        tables
    }

    pub fn pass(&self, time: TimeDelta) {
        *self.clock.0.lock().unwrap() += time;
    }
}

/// The database of one installation. On Postgres it is created for the
/// installation and dropped when the installation goes away, also when the
/// test panics, so that a test run leaves no database behind.
struct TestDatabase {
    url: String,
    /// The Postgres server the database is on, and its name there.
    on_postgres: Option<(String, String)>,
}

impl TestDatabase {
    fn sqlite_in(data: &TempDir) -> Self {
        Self {
            url: format!("sqlite://{}/corg.db?mode=rwc", data.path().display()),
            on_postgres: None,
        }
    }

    async fn create_on_postgres(server: &str) -> Self {
        let name = format!("corg_test_{:032x}", rand::random::<u128>());
        let db = Database::connect(server).await.unwrap();
        db.execute_unprepared(&format!("CREATE DATABASE {name}"))
            .await
            .unwrap();
        db.close().await.unwrap();
        let (address, _) = server.rsplit_once('/').unwrap();
        Self {
            url: format!("{address}/{name}"),
            on_postgres: Some((server.to_owned(), name)),
        }
    }
}

impl Drop for TestDatabase {
    fn drop(&mut self) {
        let Some((server, name)) = self.on_postgres.take() else {
            return;
        };
        // Dropping cannot wait for the test's own runtime, which may be
        // unwinding from a panic, so the database is dropped on a thread
        // with a runtime of its own. The installation still holds its
        // connections, which is what FORCE is for.
        let dropping = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let db = Database::connect(&server).await?;
                db.execute_unprepared(&format!("DROP DATABASE {name} WITH (FORCE)"))
                    .await?;
                db.close().await
            })
        });
        let dropped = dropping.join().expect("dropping a test database panicked");
        // A second panic while a test unwinds would abort the whole run.
        if let Err(error) = dropped {
            if std::thread::panicking() {
                eprintln!("a test database was left behind: {error}");
            } else {
                panic!("a test database was left behind: {error}");
            }
        }
    }
}

/// The stand-in models are small: 1,000 and 3,000 bytes.
pub const MODELS_SIZE: u64 = 4_000;
pub const DETECTION: &str = "detection.onnx";
pub const RECOGNITION: &str = "recognition.onnx";

/// The source hands out a file in pieces of this many bytes.
pub const PIECE: usize = 500;

fn model_content(name: &str) -> Vec<u8> {
    match name {
        DETECTION => vec![b'd'; 1_000],
        RECOGNITION => vec![b'r'; 3_000],
        _ => panic!("no model file called {name}"),
    }
}

/// The fixed version the tests expect: the checksums are those of the
/// content that [`TestModelSource`] serves until a test tells it otherwise.
fn test_model_set() -> ModelSet {
    let file = |name: &str| {
        let content = model_content(name);
        ModelFile {
            name: name.to_owned(),
            url: name.to_owned(),
            size: content.len() as u64,
            sha256: hex::encode(Sha256::digest(&content)),
        }
    };
    ModelSet {
        version: "test-models-1".to_owned(),
        files: vec![file(DETECTION), file(RECOGNITION)],
    }
}

enum Served {
    Content(Vec<u8>),
    /// The source cannot be reached.
    Unreachable,
    /// The connection drops after the first piece.
    CutOff,
}

/// Replaces the download source, so that no test needs the network.
pub struct TestModelSource {
    served: Mutex<HashMap<String, Served>>,
    requests: Mutex<Vec<String>>,
    held: watch::Sender<bool>,
}

impl TestModelSource {
    fn new() -> Self {
        Self {
            served: Mutex::new(HashMap::new()),
            requests: Mutex::new(Vec::new()),
            held: watch::Sender::new(false),
        }
    }

    fn serve(&self, name: &str, served: Served) {
        self.served.lock().unwrap().insert(name.to_owned(), served);
    }

    /// Serves the content the checksums were made from. This is what happens
    /// unless a test says otherwise.
    pub fn serve_right(&self, name: &str) {
        self.served.lock().unwrap().remove(name);
    }

    /// Serves content of the right size that is not what Corg expects.
    pub fn serve_wrong(&self, name: &str) {
        let wrong = vec![b'?'; model_content(name).len()];
        self.serve(name, Served::Content(wrong));
    }

    pub fn be_unreachable(&self, name: &str) {
        self.serve(name, Served::Unreachable);
    }

    pub fn cut_off(&self, name: &str) {
        self.serve(name, Served::CutOff);
    }

    /// Stops every download after its first piece until [`Self::release`].
    pub fn hold(&self) {
        self.held.send_replace(true);
    }

    pub fn release(&self) {
        self.held.send_replace(false);
    }

    /// The files Corg has asked for, in order.
    pub fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }
}

impl ModelSource for TestModelSource {
    fn open<'a>(&'a self, url: &'a str) -> BoxFuture<'a, Result<Box<dyn Download>, SourceError>> {
        Box::pin(async move {
            self.requests.lock().unwrap().push(url.to_owned());
            let (content, cut_off) = match self.served.lock().unwrap().get(url) {
                None => (model_content(url), false),
                Some(Served::Content(content)) => (content.clone(), false),
                Some(Served::CutOff) => (model_content(url), true),
                Some(Served::Unreachable) => return Err("the source is unreachable".into()),
            };
            let download = TestDownload {
                pieces: content.chunks(PIECE).map(<[u8]>::to_vec).collect(),
                sent: 0,
                cut_off,
                held: self.held.subscribe(),
            };
            Ok(Box::new(download) as Box<dyn Download>)
        })
    }
}

struct TestDownload {
    pieces: Vec<Vec<u8>>,
    sent: usize,
    cut_off: bool,
    held: watch::Receiver<bool>,
}

impl Download for TestDownload {
    fn next(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, SourceError>> {
        Box::pin(async move {
            if self.sent > 0 {
                self.held.wait_for(|held| !held).await?;
                if self.cut_off {
                    return Err("the connection was cut off".into());
                }
            }
            let piece = self.pieces.get(self.sent).cloned();
            self.sent += 1;
            Ok(piece)
        })
    }
}

/// Replaces the photo reader: it finds the text a test tells it to,
/// whatever the photo.
#[derive(Default)]
pub struct TestPhotoReader {
    found: Mutex<Vec<TextLine>>,
    photos: Mutex<Vec<Vec<u8>>>,
    held: Mutex<bool>,
    released: Condvar,
}

impl TestPhotoReader {
    /// The text to find on every photo from now on.
    pub fn finds(&self, lines: Vec<TextLine>) {
        *self.found.lock().unwrap() = lines;
    }

    /// The photos it was given to read, in order.
    pub fn photos(&self) -> Vec<Vec<u8>> {
        self.photos.lock().unwrap().clone()
    }

    /// Keeps every reading from finishing until [`Self::release`].
    pub fn hold(&self) {
        *self.held.lock().unwrap() = true;
    }

    pub fn release(&self) {
        *self.held.lock().unwrap() = false;
        self.released.notify_all();
    }
}

impl PhotoReader for TestPhotoReader {
    fn read(&self, photo: &[u8]) -> Result<Vec<TextLine>, PhotoReadError> {
        self.photos.lock().unwrap().push(photo.to_vec());
        let held = self.held.lock().unwrap();
        drop(self.released.wait_while(held, |held| *held).unwrap());
        Ok(self.found.lock().unwrap().clone())
    }
}

/// A line of text as the photo reader finds it: level, with its left, top,
/// right and bottom edges in pixels.
pub fn text_line(text: &str, [left, top, right, bottom]: [f32; 4]) -> TextLine {
    let corner = |x, y| Point { x, y };
    TextLine {
        text: text.to_owned(),
        corners: [
            corner(left, top),
            corner(right, top),
            corner(right, bottom),
            corner(left, bottom),
        ],
        confidence: 0.99,
    }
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

/// The SQLite database of an installation as Corg left it before it kept
/// copies of the database: [`NAME`] is its Owner, with [`PASSWORD`], and it
/// has one imported Warehouse Purchase.
const DATABASE_OF_AN_OLDER_CORG: &str =
    "tests/samples/databases/before_documents_were_kept_safe.sqlite";

/// A data folder with the database of an older Corg, which a newer Corg
/// has migrations to run on. The file of its one document is not in it.
pub fn data_of_an_older_corg() -> TempDir {
    let data = TempDir::new().unwrap();
    put_back_database_of_an_older_corg(&data);
    data
}

/// Puts the database of an older Corg in place of the one in `data`.
pub fn put_back_database_of_an_older_corg(data: &TempDir) {
    std::fs::copy(DATABASE_OF_AN_OLDER_CORG, data.path().join("corg.db")).unwrap();
}

/// A sample document from Costco, by its file name.
pub fn sample(name: &str) -> Vec<u8> {
    std::fs::read(format!("tests/samples/costco/{name}")).unwrap()
}

/// The sample return receipt with a printed total that is 2.00 more than
/// its subtotal and tax come to, so that its return Needs Review.
pub fn return_receipt_with_wrong_total() -> Vec<u8> {
    let page = String::from_utf8(sample("warehouse_return_receipt.html")).unwrap();
    let printed = "<td>Total</td><td><span>33.20-</span></td>";
    assert!(page.contains(printed));
    page.replace(printed, "<td>Total</td><td><span>35.20-</span></td>")
        .into_bytes()
}

/// Uploads a document to import, the way a browser's form does.
pub async fn upload(person: &Visitor, membership: i64, name: &str, contents: Vec<u8>) -> Response {
    let file = Part::bytes(contents).file_name(name.to_owned());
    let form = Form::new()
        .text("membership_id", membership.to_string())
        .part("file", file);
    person
        .post("/api/imports")
        .multipart(form)
        .send()
        .await
        .unwrap()
}

/// A Warehouse Purchase of these `(item number, name, quantity)` lines, at
/// $10.00 a line.
pub fn warehouse_purchase(
    membership: i64,
    purchased_on: &str,
    lines: &[(&str, &str, i64)],
) -> Value {
    json!({
        "purchased_on": purchased_on,
        "warehouse": "Seattle",
        "membership_id": membership,
        "lines": lines.iter().map(|(item_number, name, quantity)| json!({
            "item_number": item_number, "name": name, "quantity": quantity, "price_cents": 1000,
        })).collect::<Vec<_>>(),
        "tax_cents": 0,
        "total_cents": 1000 * lines.len(),
    })
}

/// What a person sees in their browser.
pub struct Page {
    pub status: u16,
    pub path: String,
    pub html: Html,
}

impl Page {
    pub async fn open(visitor: &Visitor, path: &str) -> Self {
        Self::read(visitor.get(path).send().await.unwrap()).await
    }

    /// Opens `path` again and again until it says `text`.
    pub async fn open_until(visitor: &Visitor, path: &str, text: &str) -> Self {
        let said = async {
            loop {
                let page = Self::open(visitor, path).await;
                if page.text().contains(text) {
                    return page;
                }
                sleep(Duration::from_millis(5)).await;
            }
        };
        let waited = timeout(Duration::from_secs(10), said).await;
        waited.unwrap_or_else(|_| panic!("{path} never said {text:?}"))
    }

    /// Fetches the part of the page that refreshes itself, as the browser
    /// does, until it says `text`.
    pub async fn refreshed_part(&self, visitor: &Visitor, text: &str) -> Self {
        let refreshing = Selector::parse("[hx-get][hx-trigger^=every]").unwrap();
        let mut refreshing = self.html.select(&refreshing);
        let part = refreshing.next().expect("nothing refreshes itself");
        Self::open_until(visitor, part.attr("hx-get").unwrap(), text).await
    }

    /// Opens the page that a link with this text leads to.
    pub async fn follow(&self, visitor: &Visitor, link: &str) -> Self {
        let links = Selector::parse("a[href]").unwrap();
        let mut links = self.html.select(&links);
        let found = links.find(|a| a.text().collect::<String>() == link);
        Self::open(visitor, found.expect("no link").attr("href").unwrap()).await
    }

    /// Fills in the page's only form and sends it.
    pub async fn submit_only(&self, visitor: &Visitor, fields: &[(&str, &str)]) -> Self {
        self.submit_form(visitor, "form[method=post]", fields).await
    }

    /// Fills in the page's form that goes to `action` and sends it.
    pub async fn submit(&self, visitor: &Visitor, action: &str, fields: &[(&str, &str)]) -> Self {
        let form = format!("form[method=post][action='{action}']");
        self.submit_form(visitor, &form, fields).await
    }

    async fn submit_form(&self, visitor: &Visitor, form: &str, fields: &[(&str, &str)]) -> Self {
        let form = Selector::parse(form).unwrap();
        let form = self.html.select(&form).next().expect("no form");
        for (name, _) in fields {
            let field = Selector::parse(&format!("[name={name}]")).unwrap();
            assert!(form.select(&field).next().is_some(), "no field {name}");
        }
        let action = form.attr("action").unwrap();
        Self::read(visitor.post(action).form(fields).send().await.unwrap()).await
    }

    /// Presses the button of the page's form that goes to `action`.
    pub async fn press(&self, visitor: &Visitor, action: &str) -> Self {
        let form = format!("form[method=post][action='{action}'] button");
        assert_eq!(self.texts(&form).len(), 1, "no form to {action}");
        Self::read(visitor.post(action).send().await.unwrap()).await
    }

    /// Chooses a file in the page's import form and sends the form.
    pub async fn import(&self, visitor: &Visitor, name: &str, file: Vec<u8>) -> Self {
        let form = "form[method=post][action='/import'][enctype='multipart/form-data']";
        assert_eq!(
            self.attributes(&format!("{form} input[type=file]"), "name"),
            ["file"]
        );
        let membership = self.attributes(
            &format!("{form} select[name=membership_id] option"),
            "value",
        );
        let file = Part::bytes(file).file_name(name.to_owned());
        let form = Form::new()
            .text("membership_id", membership[0].clone())
            .part("file", file);
        Self::read(
            visitor
                .post("/import")
                .multipart(form)
                .send()
                .await
                .unwrap(),
        )
        .await
    }

    /// Chooses a file in the page's form that goes to `action` and sends it.
    pub async fn attach(&self, visitor: &Visitor, action: &str, name: &str, file: Vec<u8>) -> Self {
        let field = format!(
            "form[method=post][action='{action}'][enctype='multipart/form-data'] input[type=file]"
        );
        let field = self.attributes(&field, "name");
        let field = field.first().expect("no file field").clone();
        let file = Part::bytes(file).file_name(name.to_owned());
        let form = Form::new().part(field, file);
        Self::read(visitor.post(action).multipart(form).send().await.unwrap()).await
    }

    pub async fn read(response: Response) -> Self {
        Self {
            status: response.status().as_u16(),
            path: response.url().path().to_owned(),
            html: Html::parse_document(&response.text().await.unwrap()),
        }
    }

    /// Everything the page says, with single spaces.
    pub fn text(&self) -> String {
        let text: String = self.html.root_element().text().collect();
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The text of each element that `selector` finds, with single spaces.
    pub fn texts(&self, selector: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found
            .map(|element| {
                let text: String = element.text().collect();
                text.split_whitespace().collect::<Vec<_>>().join(" ")
            })
            .collect()
    }

    /// What each element that `selector` finds has as this attribute.
    pub fn attributes(&self, selector: &str, name: &str) -> Vec<String> {
        let selector = Selector::parse(selector).unwrap();
        let found = self.html.select(&selector);
        found
            .map(|element| element.attr(name).unwrap_or_default().to_owned())
            .collect()
    }

    pub fn values(&self, selector: &str) -> Vec<String> {
        self.attributes(selector, "value")
    }

    pub fn links(&self, selector: &str) -> Vec<String> {
        self.attributes(selector, "href")
    }
}
