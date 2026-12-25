# Keep every Document; the records can be made again

A household cannot get a receipt back once it is gone, but Corg can always read one again. So the Document is what Corg protects, and the purchases and returns read from it are not: a Document must survive a crash during an import and a bug in Corg, and reading a purchase or return again from its Document replaces what people changed by hand.

Corg never deletes the file of a Document. A file that is no longer wanted moves to a holding folder and stays there. A purchase or return that was imported points to the Document it was read from.

## Considered Options

- **Keep a file that Corg cannot read, for a later version to read.** Rejected: a Document is evidence of a purchase or return, and such a file is evidence of nothing yet. The person still has it and can import it again.
- **Keep the page from costco.com as it was saved.** Rejected: it can hold the person's session with costco.com. The Document is the page with its scripts, comments and credentials taken out.
- **Keep a checksum of each Document and check it.** Rejected for now: silent damage on the disk and the loss of the machine are the job of backups and of the file system, not of Corg.
- **Read again without touching a person's corrections.** Rejected: Corg does not record which values it read and which a person changed. The person is told what will go and accepts it.
- **Delete a removed file after 30 days, as Trash does for records.** Put off until Corg has a screen to see and restore what is in the holding folder. Until then nothing empties it.

## Consequences

- A file is flushed to disk before Corg says that an import worked. After a crash before that, nothing is recorded and the person imports again.
- On SQLite, Corg copies the database before it runs a migration, does not start if the copy fails, and keeps the last three copies. On Postgres it cannot, so it says that a migration will run, and the README says to dump first.
- At startup Corg reports a Document without its file, and a file without its Document, to the Owner. It repairs and deletes nothing itself.
- The holding folder only grows, and it is not in a backup. A person who must destroy a file, for privacy or for space, deletes it from the disk by hand.
- "Permanently removed" in Trash means that Corg no longer has the record. The files are still in the holding folder.
- A purchase or return that was imported before this decision does not point to a Document, so it cannot be read again.
