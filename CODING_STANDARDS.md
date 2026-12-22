# Coding standards

For whoever reviews a change. Each of these takes judgement: what `scripts/check.sh` already enforces is left out. A review is done when the change has been held against every one.

- **Rules live in application code.** A rule or a permission is decided in `src/app/`. A page or API handler in `src/http/` only turns a request into a call and the answer into a response ([ADR 0004](docs/adr/0004-render-the-web-ui-on-the-server.md)).
- **One database's feature is a listed exception.** A query or migration that needs something only SQLite or only Postgres has is listed under Exceptions in [ADR 0003](docs/adr/0003-support-sqlite-and-postgres-through-seaorm.md) and has a comment at the site that points there.
- **Purchases and returns share code.** Where the two behave the same, as with documents, import, Needs Review and Trash, one piece of code serves both.
- **A migration is a new file.** A change to the schema is a new file in `src/db/migration/`, added at the end of `Migrator::migrations`. The existing ones stay as they were when installations ran them.
- **A page is reviewed by looking at it.** A change to a page is held against [ADR 0006](docs/adr/0006-follow-the-gnome-hig-in-the-web-ui.md) in the browser: in light and in dark, at a narrow width and a wide one.
- **Money is whole cents.** An amount is an integer number of cents from the parser to the database. Dollars exist only where a person types or reads them (`src/money.rs`).
- **Tests go through the HTTP API.** A test drives a running `Installation` as a person's browser or the extension would (`tests/corg/support.rs`) and judges what comes back.
