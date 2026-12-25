# Support SQLite and Postgres through SeaORM

An installation uses SQLite by default, because one household does not need a database server, but moving to Postgres must stay easy. We access the database through SeaORM, which supports both from the same Rust code. Using SQLx directly would often mean maintaining separate SQL for each database, and supporting both in one build takes more work with Diesel.

## Consequences

- Queries and migrations avoid features that only one of the databases has.
- The API tests run against both databases from the first ticket, so differences are found early.
- Changing the connection setting does not move existing data. Backups therefore use a format that does not depend on the database, so one made on SQLite can be restored on Postgres.

## Exceptions

Four places do something for one database only. Each is deliberate, has a comment that points here, and is covered by the tests that run against both databases. A new one is added to this list.

- Restoring a backup on Postgres moves each id sequence past the restored ids (`src/app/backups.rs`). Postgres does not notice ids it did not hand out itself, and SQLite needs nothing.
- Creating a backup on Postgres reads in a repeatable-read transaction (`src/app/backups.rs`), so that all records are from one moment. A SQLite transaction reads from one moment already.
- The migration that attaches documents to returns rebuilds the `document` table on SQLite (`src/db/migration/return_documents.rs`). SQLite cannot make an existing column optional or add a foreign key to an existing table.
- Before a migration, Corg copies a SQLite database with `VACUUM INTO` (`src/db/mod.rs`, [ADR 0007](0007-keep-every-document.md)). It cannot copy a Postgres database, so there it only logs that a migration will run.
