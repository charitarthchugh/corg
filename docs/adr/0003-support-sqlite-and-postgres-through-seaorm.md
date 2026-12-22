# Support SQLite and Postgres through SeaORM

An installation uses SQLite by default, because one household does not need a database server, but moving to Postgres must stay easy. We access the database through SeaORM, which supports both from the same Rust code. Using SQLx directly would often mean maintaining separate SQL for each database, and supporting both in one build takes more work with Diesel.

## Consequences

- Queries and migrations avoid features that only one of the databases has.
- The API tests run against both databases from the first ticket, so differences are found early.
- Changing the connection setting does not move existing data. Backups therefore use a format that does not depend on the database, so one made on SQLite can be restored on Postgres.
