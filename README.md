# Corg

A self-hosted record, shared by one household, of what it bought from Costco US and what it took back.

Corg is at an early stage. So far you can set up an installation, sign in and sign out. The Owner can also add people to the household as Members, remove their access, and name the household in the settings. A developer can also try the photo reader on a receipt photo from the command line. It is not connected to the app yet.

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

You need a current stable [Rust toolchain](https://rustup.rs) and a C and C++ compiler.

```sh
cargo run
```

## Read a photo of a receipt

Corg reads photos on its own machine with PaddleOCR's PP-OCRv6 Small models, run by ONNX Runtime. The photo reader is not part of the app yet, but you can run it on a JPEG or PNG. The models are not shipped with Corg, so download them first (about 30 MB):

```sh
scripts/download-photo-models.sh photo-models
cargo run --release -- read-photo tests/samples/costco/warehouse_receipt_photo.jpg
```

It prints one line for each line of text it finds, from the top of the photo down, as three fields separated by tabs:

```text
219,875 770,880 769,937 219,933	0.959	1346909 KS 0RG 2% 4L
898,880 1041,880 1041,940 898,940	1.000	10.29
```

The first field is the position: the top left, top right, bottom right and bottom left corners of the line, in pixels from the top left of the photo. The second is the confidence, from 0 to 1. The third is the text. A photo that its EXIF data says was taken sideways is turned the right way up first, and positions are given on the turned photo.

As the example shows, the reader makes mistakes (`0RG` for `ORG`). It only reads text and where it is. It does not work out which price belongs to which item.

To try the larger Medium models, download them to another folder with `scripts/download-photo-models.sh photo-models-medium medium` and set `CORG_PHOTO_MODELS` to it.

Building Corg downloads ONNX Runtime and links it into the `corg` program, so there is nothing more to install. The build needs a C++ compiler for this, and the program needs the C++ standard library when it runs.

## Settings

Corg reads its settings from environment variables.

| Variable | Default | Meaning |
| --- | --- | --- |
| `CORG_DATABASE_URL` | `sqlite://corg.db?mode=rwc` | The database. `mode=rwc` lets SQLite create the file. For Postgres, use `postgres://user:password@host/database`. |
| `CORG_LISTEN` | `127.0.0.1:3000` | The address and port to listen on. |
| `CORG_SECURE_COOKIES` | `false` | Set to `true` when people reach Corg over HTTPS. Signing in then stops working over plain HTTP. |
| `CORG_PHOTO_MODELS` | `photo-models` | The folder holding the photo-reading models. |
| `RUST_LOG` | `info` | How much to log. |

The Docker image sets `CORG_DATABASE_URL` to `sqlite:///data/corg.db?mode=rwc`, `CORG_LISTEN` to `0.0.0.0:3000` and `CORG_PHOTO_MODELS` to `/data/photo-models`.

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

The photo reader has its own tests, which run the real models on the sample photo. They need the downloaded models, so `cargo test` alone skips them:

```sh
scripts/download-photo-models.sh photo-models
CORG_PHOTO_MODELS=photo-models cargo test --test photo_reader -- --ignored
```

To test the Docker image, and that it can read a photo:

```sh
docker build --tag corg .
scripts/test-image.sh corg photo-models
```

Every push also runs `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`.
