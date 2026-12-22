# Corg

A self-hosted record, shared by one household, of what it bought from Costco US and what it took back.

Corg is at an early stage. So far you can set up an installation, sign in and sign out. The Owner can also add people to the household as Members, remove their access, and name the household in the settings.

Everyone in the household can record its Costco memberships, and record a Warehouse Purchase by hand with its purchase lines, tax and total. They can all browse the purchases, newest first, open one and correct it, and a purchase stays when the person who added it is removed. Purchase lines with the same Costco item number share one product, and the product's page shows every purchase line for it.

On a product's page, anyone in the household can correct its name, which keeps the text printed on the receipt beside it, give it one category, and mark it as a service, such as fuel, a car wash or a membership fee. Each change applies to every purchase line for the product. Categories are added and renamed under Categories.

They can also record an Online Order by its order number, with its purchase lines, shipping, fees, tax and total. Corg refuses a second purchase with the same order number and points to the first. Each line of an Online Order is Ordered, Shipped, Delivered or Cancelled, and its quantity can be divided between these for a split shipment. Anyone can change a line's progress, also to put right progress set by mistake. Online Orders appear in the list of purchases with their order number, where a Warehouse Purchase shows its warehouse.

## Run it with Docker

```sh
docker build --tag corg .
docker run --detach --name corg --publish 127.0.0.1:3000:3000 --volume corg-data:/data corg
```

Open <http://localhost:3000> and create your sign-in. The first person to do this becomes the Owner, and setup then closes for good, so do it before letting anyone else reach the installation.

Once signed in, the Owner adds everyone else under People. A Member signs in with the name and password the Owner chose for them. Removing a person signs them out everywhere at once.

The data is in the `corg-data` volume. It survives restarts and replacing the container.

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
| `CORG_LISTEN` | `127.0.0.1:3000` | The address and port to listen on. |
| `CORG_SECURE_COOKIES` | `false` | Set to `true` when people reach Corg over HTTPS. Signing in then stops working over plain HTTP. |
| `RUST_LOG` | `info` | How much to log. |

The Docker image sets `CORG_DATABASE_URL` to `sqlite:///data/corg.db?mode=rwc` and `CORG_LISTEN` to `0.0.0.0:3000`.

Changing `CORG_DATABASE_URL` does not move existing data.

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
