# Corg

A self-hosted record, shared by one household, of what it bought from Costco US and what it took back.

Corg is at an early stage. So far you can set up an installation, sign in and sign out. The Owner can also add people to the household as Members, remove their access, name the household in the settings, and download the photo-reading models.

Everyone in the household can record its Costco memberships, and record a Warehouse Purchase by hand with its purchase lines, tax and total. They can all browse the purchases, newest first, open one and correct it, and a purchase stays when the person who added it is removed. Purchase lines with the same Costco item number share one product, and the product's page shows every purchase line for it.

A purchase line can have a discount, and a purchase can have an order-wide discount. Corg shows each line's Price Paid: what it cost after its own discount and its share of the order-wide discount, before tax and, on an Online Order, before shipping and fees. The order-wide discount is shared in proportion to what each line cost after its own discount. Each share is rounded down to a whole cent, and the cents left over go one each to the lines that lost the largest fraction of a cent, the earlier line first when two lost the same, so the shares always add up to the discount exactly. A discount larger than what it applies to is refused.

On a product's page, anyone in the household can correct its name, which keeps the text printed on the receipt beside it, give it one category, and mark it as a service, such as fuel, a car wash or a membership fee. Each change applies to every purchase line for the product. Categories are added and renamed under Categories.

They can also record an Online Order by its order number, with its purchase lines, shipping, fees, tax and total. Corg refuses a second purchase with the same order number and points to the first. Each line of an Online Order is Ordered, Shipped, Delivered or Cancelled, and its quantity can be divided between these for a split shipment. Anyone can change a line's progress, also to put right progress set by mistake. Online Orders appear in the list of purchases with their order number, where a Warehouse Purchase shows its warehouse.

Under Kept, everyone sees the goods the household received and has not returned: each product with the quantity Kept and the purchase lines behind it. Warehouse goods count as soon as they are purchased, and online goods once they are Delivered. Services and Cancelled lines never count. Kept is worked out from the purchases, so correcting a purchase or a line's progress changes it at once.

Anyone in the household can attach documents to a purchase as evidence: PDFs, photos and screenshots. A document must be a PDF, a JPEG or a PNG of at most 20 MB, and Corg judges that by the contents of the file, not its name. Everyone signed in can view a document in the browser, download it exactly as it was attached, and remove one attached by mistake.

Under Import, anyone in the household can upload the receipt of a Warehouse Purchase instead of typing it. See [Import a receipt](#import-a-receipt).

## Run it with Docker

```sh
docker build --tag corg .
docker run --detach --name corg --publish 127.0.0.1:3000:3000 --volume corg-data:/data corg
```

Open <http://localhost:3000> and create your sign-in. The first person to do this becomes the Owner, and setup then closes for good, so do it before letting anyone else reach the installation.

Once signed in, the Owner adds everyone else under People. A Member signs in with the name and password the Owner chose for them. Removing a person signs them out everywhere at once.

## Import a receipt

On costco.com, open Orders and Purchases, choose Warehouse, and open a receipt with View Receipt. Then either save the page with the receipt open, or choose Print Receipt and save it as a PDF. Upload that file under Import and choose the membership the purchase was made on.

Corg reads the warehouse, the date, the purchase lines, the tax and the total, and records a Warehouse Purchase. A discount printed under a line, such as `/ 5331 4.00-`, is taken off the purchase line for the item it names. The file is kept as a document of the purchase, so you can check what was read.

If the purchase lines do not add up to the printed subtotal and total, the purchase Needs Review. It says what the difference is, and it does not count towards Kept. Everything that Needs Review is listed under Needs Review. Open a purchase there, correct it if it was read wrongly, and approve it: from then on it counts. Correcting alone does not approve it.

Corg recognises a receipt by the number under its barcode. Importing the same receipt again, as a page or as a PDF, opens the purchase it already has and changes nothing, so corrections stay.

If Corg cannot read a file, it says why and offers to record the purchase by hand. It reads only warehouse receipts so far: not online orders, returns or photos.

A saved page comes from outside, so Corg never runs it or shows it as a page. Before keeping it, Corg removes its scripts, fields and attributes named after a login token or other credential, and anything shaped like a login token. Viewing the document shows the page's source as plain text.

The PDFs Corg was tested on are browser prints of sample pages, not PDFs that Costco produced. If a real one is read wrongly, the purchase will usually Need Review because it does not add up.

## Photo-reading models

Corg will read photos of paper receipts on your own server. The models for this do not come with Corg. After creating the Owner's sign-in, setup offers to download them and shows the size first, about 31 MB. You can skip this and finish setup: the Owner can start the download later under Settings, which also show whether the models are installed. Only the Owner can start it.

Corg downloads one fixed version of the PP-OCRv6 Small models from `huggingface.co` and checks every file against a known checksum. A file that does not match is deleted and never used. If the download fails or is interrupted, start it again from the same page. Files that already arrived whole are not downloaded again.

The models are kept in the `photo-models` folder of the data folder, so they survive restarts and upgrades.

## Where the data is

The documents are kept in the `documents` folder of the data folder, one file each under a name Corg chooses. That includes the files purchases were imported from.

In Docker, the data, documents included, is in the `corg-data` volume. It survives restarts and replacing the container.

To reach Corg from other devices, put it behind a reverse proxy that provides HTTPS and set `CORG_SECURE_COOKIES=true`.

## Run it from source

You need a current stable [Rust toolchain](https://rustup.rs) and a C compiler.

```sh
cargo run
```

## Settings

Corg reads its settings from environment variables.

| Variable | Default | Meaning |
| --- | --- | --- |
| `CORG_DATABASE_URL` | `sqlite://corg.db?mode=rwc` | The database. `mode=rwc` lets SQLite create the file. For Postgres, use `postgres://user:password@host/database`. |
| `CORG_DATA_DIR` | `data` | The folder for data that is not in the database: the documents and the photo-reading models. |
| `CORG_LISTEN` | `127.0.0.1:3000` | The address and port to listen on. |
| `CORG_SECURE_COOKIES` | `false` | Set to `true` when people reach Corg over HTTPS. Signing in then stops working over plain HTTP. |
| `RUST_LOG` | `info` | How much to log. |

The Docker image sets `CORG_DATABASE_URL` to `sqlite:///data/corg.db?mode=rwc`, `CORG_DATA_DIR` to `/data` and `CORG_LISTEN` to `0.0.0.0:3000`.

Changing `CORG_DATABASE_URL` or `CORG_DATA_DIR` does not move existing data. The database and the documents in the data folder belong together: back up and move both.

If a reverse proxy is in front of Corg, let it pass requests of at least 21 MB, or large documents are refused before they reach Corg.

## Test it

The tests run on SQLite unless they are given a Postgres server:

```sh
cargo test
```

To run the same tests on Postgres, start a throwaway server. Each test creates its own database there and leaves it behind.

```sh
docker run --detach --rm --name corg-test-postgres --env POSTGRES_PASSWORD=corg --publish 127.0.0.1:5432:5432 postgres:18-alpine
CORG_TEST_POSTGRES_URL=postgres://postgres:corg@localhost:5432/postgres cargo test
docker stop corg-test-postgres
```

The parsers are tested on the Costco pages, PDFs and photo in `tests/samples/costco`. Its `README.md` says where each came from and what is missing. After changing a page there, print its PDF again with `scripts/print-samples.sh`, which needs Chromium.

To test the Docker image:

```sh
docker build --tag corg .
scripts/test-image.sh corg
```

Every push also runs `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`.
