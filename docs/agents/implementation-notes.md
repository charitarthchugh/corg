# Implementation notes

What the people who built each area learned that the code does not say in one place. Read the section for the area you are changing. Every line was checked against the code when it was written here: correct a line in the change that makes it untrue.

## Migrations

- Migrations run in the order of the list in `Migrator::migrations` (`src/db/migration.rs`), not in the order of their names. The numbers in the names follow tickets and are out of step with the list (`..._000022_move_to_trash` runs before `..._000020_connect_extensions`). Add a new one at the end of the list.
- SQLite cannot make an existing column optional or add a foreign key to an existing table. `src/db/migration/return_documents.rs` rebuilds the table on SQLite for that, and is listed in ADR 0003.
- A new table or column also has to reach backups: see Backups.
- `db::connect` (`src/db/mod.rs`) copies a SQLite database into `database-copies` in the data folder before it runs a migration, and keeps the last three copies. A new database is not copied. When the copy fails, it gives an error before any migration runs. On Postgres it only logs.
- `tests/samples/databases/before_documents_were_kept_safe.sqlite` is the SQLite database of an installation from before `..._000024_remember_documents_read_from`. `Installation::start_in(data_of_an_older_corg())` starts on it, so every later migration runs on it in `tests/corg/migrations.rs`.

## Locks

- A transaction that changes what can be returned on a purchase (its lines, what was received, a match, moving it to or from Trash) starts with `lock_purchase` or `lock_purchases_of_lines`, and one that changes a return starts with `lock_return` (`src/app/locks.rs`). The lock is the first statement: later, SQLite can deadlock and Postgres no longer serialises.
- Where one transaction takes both, the existing code locks the return first, then the purchases (`correct_return`, `restore_return`).
- A transaction that puts a Cardholder on a membership or takes one off starts with `lock_membership`. That is what keeps a membership at two Cardholders when several requests arrive at once: the database only keeps a person from being on a membership twice.
- Code that lowers what was received on a purchase line also checks `returned_quantities`, so that confirmed return lines never take more than was received.

## Kept and matches

- Kept is worked out by `Corg::kept` (`src/app/kept.rs`) each time and never stored. It leaves out purchases that Need Review and purchases in Trash, and subtracts confirmed return lines.
- A Suggested Match is worked out from `Corg::kept` and never stored. `return_line.purchase_line_id` is set only when a person confirmed the match.
- A return that Needs Review cannot have its lines matched, which is what keeps it out of Kept.
- Whatever changes a purchase line's price or discounts calls `price_adjustments::check_within_price_paid`: a line's Price Adjustments never total more than its Price Paid.
- On an Online Order line the four progress quantities add up to the quantity. On a Warehouse Purchase line they are all 0.

## Trash

- `deleted_at` set means in Trash. Every query that lists or counts purchases or returns filters `DeletedAt.is_null()`, and `load_purchase` and `load_return` do not find what is in Trash.
- Moving a purchase or return to Trash takes its confirmed matches out of `return_line` and remembers them in `match_before_trash`. Restoring confirms again those that the rules of `confirm_match` still allow.
- Permanent removal clears what the database's cascades do not: the remembered matches and the lines' Price Adjustments (`price_adjustments::remove_with_lines`). Deleting a row cascades to its `document` rows but leaves their files in the documents folder, so it then moves the files to the holding folder (`set_aside_document_files`).
- Removal is lazy. `remove_expired_from_trash` runs when Corg starts, hourly, and before Trash is listed, a restore, an import and recording an Online Order. New code that would trip over an expired record calls it first.
- An import that recognises a repeat also recognises one whose record is in Trash, and answers `in_trash` with an offer to restore (`imported_before` in `src/app/imports.rs`).
- A test that lets 30 days pass signs in again: a session lasts 30 days too.

## Documents

- Corg never deletes the file of a document (ADR 0007). Whatever drops a `document` row moves its file to the holding folder, `removed-documents` in the data folder, with `set_aside_document_file` (`src/app/documents.rs`). Nothing reads or empties that folder.
- `Corg::check_documents` runs once, when Corg starts, after `remove_expired_from_trash`: `main` and `Installation::serve` in the tests both call it. It compares the `document` rows with the names in the documents folder, logs what differs and keeps it for `documents_check`, which Settings and `GET /api/documents/check` show to the Owner. It changes nothing.
- Every file of a document is written by `store_document`: to `<stored_as>.part`, flushed, renamed, and the folder flushed, before the record is inserted. A transaction that is abandoned after it sets the file aside.

## Backups

- A backup is a ZIP of `backup.json` and `documents/<stored_as>` (`src/app/backups.rs`). It holds every table except `session`, so also what is in Trash (`deleted_at`, `match_before_trash`) and the extension connections, and it holds every document file. The photo-reading models, the holding folder and the copies of the database are left out.
- A new table goes into `Records`, `Records::read`, `Records::insert` (after the tables it refers to) and, when the database hands out its ids, `TABLES_WITH_OWN_IDS`, and gets a row in `fill` in `tests/corg/backups.rs`. `every_kind_of_record_is_in_a_backup` fails until then. A table left out on purpose goes in `NOT_IN_A_BACKUP` there. A table added after backups existed also gets `#[serde(default)]` in `Records`, as `cardholder` has, so that older backups still restore.
- A new or changed column reaches a backup through its `Model`, but a backup made before the change no longer reads. Give the field `#[serde(default)]`, or raise `FORMAT_VERSION` and read the old version too.

## Import

- Every upload goes through `Corg::import_document`, and the parsers in `src/import/` share one reader of rows. A new layout is a parser there. The online order parser is tried first and steps aside unless it finds an order number and a line.
- A repeat is recognised by the receipt number or the order number. A photo that does not show the number cannot be recognised as a repeat.
- A repeat import of an Online Order only moves progress forward and changes nothing else.
- An import keeps its upload with `store_document_read_from`, which sets `read_from_document_id` on the purchase or return. The column has no foreign key, because `document` already refers to both tables: `remove_document` refuses that document, and nothing else drops a `document` row while its purchase or return exists.
- pdf-extract glues rows together, drops spaces where a cell wraps and adds them inside words. Parsers find a row by its pattern anywhere in the text and never compare names exactly.
- `PhotoReader::read` is synchronous and takes seconds, so it runs inside `spawn_blocking`. The order of the lines it returns does not pair a price with its item: `src/import/photo.rs` pairs them by position.
- A saved page is stored only after `saved_page::without_secrets` and is served as plain text in a sandbox. Only import stores HTML: attaching a document refuses it.

## Reading again

- `read_purchase_again` and `read_return_again` (`src/app/read_again.rs`) use the rules of a first import from `src/app/imports.rs`: `receipt_lines`, `order_lines`, `check_refunds`, `why_review_receipt` and `why_review_order`. A rule that changes for imports changes there, for both.
- They read the file before the transaction starts, because a photo takes seconds. The transaction then locks, loads the record again and refuses if `read_from_document_id` changed meanwhile.
- The lines are deleted and inserted, so their ids change. Whatever refers to a purchase line or a return line by id is cleared first: confirmed matches, `match_before_trash` (`forget_matches_to_lines` in `src/app/trash.rs`) and Price Adjustments. A new table that refers to a line needs the same there.
- Every refusal comes before the warning, so a person is never asked to accept a reading that cannot happen. Without `accept` nothing is written: the transaction is dropped.
- A receipt number that the new reading finds fills in an empty one, unless another purchase or return has it. It never replaces one, and a reading without a number keeps the recorded one.
- A product that exists is not touched. Only a product that the new reading adds gets the service mark from the document.
- The tests make a document unreadable by writing into the `documents` folder of the installation's data folder (`damage_the_document` in `tests/corg/read_again.rs`).

## Extension

- A connection code is accepted by `GET /api/extension` and `POST /api/imports` and nothing else (the `Saving` extractor in `src/http/api/extension.rs`).
- Corg sends no CORS headers. The extension reaches it through an optional host permission for the installation's address, asked for when connecting.
- The extension has no background worker, which the smoke test asserts, and `corg.js` is the only file that sends anything.
- The smoke test stands in for the browser and for costco.com. The permission prompt, capturing a live tab, and how costco.com reacts to the clicks of saving several purchases have not been tried in a real browser.

## Tests

- reqwest is built without a TLS provider, so every client needs one installed first, as `Installation::visitor` does.
- `Installation::on_sqlite()` is on SQLite whatever the run uses, so with `CORG_TEST_POSTGRES_URL` set the cross-database backup tests really cross.