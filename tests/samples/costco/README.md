# Costco samples

Pages, PDFs and a photo of the kinds Corg imports, for the tests of its parsers and its photo reader. Each sample is one or more documents with the same name (`.html`, `.pdf`, `.jpg`) and a `.json` file holding its expected result. `tests/corg/samples.rs` checks the set against itself.

No sample contains a real name, address, membership number, payment detail or token. Membership numbers and the last four digits of cards are zeros, the person is "Alex Example" of 1 Example Way, Synthville, and the warehouse is the made-up Synthville #999.

## The samples

Status is one of:

- **Real**: a document Costco issued, with personal details removed.
- **Rebuilt**: the content of a real document, typed into a made-up page with made-up identifiers.
- **Made up**: invented. Where it says "layout guessed", no real example was available, so do not treat its wording or structure as evidence of what Costco shows.

| Sample | What it is | Status | Source and licence |
| --- | --- | --- | --- |
| `warehouse_purchase_list.html` | The Warehouse tab of Orders and Purchases, listing three warehouse purchases | Made up, structure copied from the live page by the source's author | [willchan/pandabase](https://github.com/willchan/pandabase/tree/main/agent/tools/tests/fixtures/costco) `orders_warehouse.html`, MIT, unchanged |
| `warehouse_receipt.html` | The same tab with the receipt of the first purchase open: five lines, one bought twice ("2 @ 6.99") | Made up, structure copied from the live page by the source's author | pandabase `orders_warehouse_receipt.html`, MIT, unchanged |
| `warehouse_receipt.pdf` | That receipt printed to PDF | Made up. Printed by Chromium, not produced by Costco | Printed from `warehouse_receipt.html` |
| `warehouse_receipt_discounts.html` | A receipt with 20 lines, three line discounts and a line bought twice | Rebuilt: the lines, discounts and totals of a real US receipt. The membership number, card, warehouse, register, transaction, operator, date and time are made up | Receipt table from [clayreimann/costco-export](https://github.com/clayreimann/costco-export), MIT. The page around it is the pandabase shell, MIT |
| `warehouse_receipt_discounts.pdf` | That receipt printed to PDF | Rebuilt. Printed by Chromium, not produced by Costco | Printed from `warehouse_receipt_discounts.html` |
| `warehouse_receipt_wrong_total.html`, `warehouse_receipt_wrong_total.pdf` | A receipt that **deliberately does not add up**: its lines come to 46.47 but it prints a subtotal of 48.47, so its total is 2.00 too high | Made up | Written for Corg on the pandabase shell, MIT |
| `warehouse_return_receipt.html`, `warehouse_return_receipt.pdf` | A return of the bath tissue and one of the two almond milks bought on `warehouse_receipt.html` | Made up, layout guessed: a purchase receipt with a minus after every amount and REFUND for PURCHASE | Written for Corg on the pandabase shell, MIT |
| `warehouse_receipt_photo.jpg` | A photo of a paper warehouse receipt from Costco Canada: six lines, a line discount and a line bought twice | Real, redacted by the source's author | [Endle/beanbeaver-android](https://github.com/Endle/beanbeaver-android), MIT, unchanged. The source's expected result named only five prices and the total. The rest of `warehouse_receipt_photo.json` was read off the photo by hand |
| `online_order_list.html` | The Online tab of Orders and Purchases, listing two delivered online orders | Made up, structure copied from the live page by the source's author | pandabase `orders_online.html`, MIT, unchanged |
| `online_order_delivered.html` | The details of a delivered online order with two lines, one of quantity 2 | Made up, structure copied from the live page by the source's author | pandabase `order_details_delivered.html`, MIT, unchanged |
| `online_order_delivered.pdf` | That page printed to PDF | Made up. Printed by Chromium, not produced by Costco | Printed from `online_order_delivered.html` |
| `online_order_in_progress.html`, `online_order_in_progress.pdf` | The details of an online order with one line each Delivered, Shipped, Ordered and Cancelled, a discount on the order and a shipping charge | Made up, layout guessed for everything but the delivered shipment | Written for Corg on the pandabase shell, MIT |

The licence notices are in `licences/`. pandabase's own notes on the live pages, which are worth reading before writing a parser, are in its [fixtures README](https://github.com/willchan/pandabase/blob/main/agent/tools/tests/fixtures/costco/README.md).

More redacted receipt photos are in [Endle/beanbeaver](https://github.com/Endle/beanbeaver). It is GPL-2.0, so use them only for checks on your own machine and do not add them here.

## Expected results

Amounts are whole cents. A purchase or return has:

- `kind`: `warehouse_purchase`, `online_order` or `return`. The two lists are `warehouse_purchase_list` and `online_order_list` and hold `purchases` or `orders` instead of lines.
- `adds_up`: `false` only for the sample that is deliberately wrong.
- `receipt_number` (the number under a warehouse receipt's barcode) or `order_number`, with `date`, and `time` and `warehouse` where printed.
- `lines`: each with `item_number`, `name` without the asterisks Costco prints around some names, `quantity`, `unit_price_cents`, `price_cents` (the amount printed for the line, before its discount), `discount_cents` (the line discount printed under it), and `taxed` on a receipt or `progress` on an online order.
- `subtotal_cents`, `order_discount_cents`, `shipping_cents`, `fees_cents`, `tax_cents` and `total_cents`, as printed.

A sample adds up when its lines' prices less their discounts equal the subtotal, and the subtotal less the order discount plus shipping, fees and tax equals the total. A Cancelled line is printed but is left out of both sums. A return records what was refunded as positive amounts.

## Printing the PDFs

`scripts/print-samples.sh` prints them with headless Chromium. A receipt is printed as "Print Receipt" does it, with only the receipt from the dialog. An order's details page is printed whole. Run it again after changing a page.

## What `pdf-extract` made of them

`pdf-extract` 0.12 was run on all six PDFs (the test `pdf_extract_reads_each_line_of_a_sample_pdf_in_order`). **Result: keep it.**

- Columns are not jumbled. Every receipt line comes out on one line of text in the printed order: item number, name, amount, tax flag. Every order line comes out as name, item number, unit price, quantity, total. Subtotal, tax and total follow their labels.
- It sometimes runs a row into the next with nothing between them: `2 @ 6.99E 9000103 KS ALMOND MLK 13.98 N`, and `TOTAL NUMBER OF ITEMS SOLD = 611/07/2026` for 6 items on 11/07/2026. A parser must find lines by their pattern, not by where a line of text starts, and must not trust the count of items sold.
- It drops the space where a cell wraps onto a second line (`KS BATHTISS`, `CHIPread`) and adds spaces inside some words (`B uy A gain`). Item numbers and amounts were never affected, but a name read from a PDF can differ from the same name on the page.
- For comparison, Poppler's `pdftotext` kept the rows only with `-layout`. Without it, it put every amount in a block after the rest of the receipt.

This is weaker evidence than it looks: the PDFs are Chromium prints of pages without Costco's styles. Try a PDF that Costco produced before relying on it.

## What the photo reader made of the photo

The photo reader (PP-OCRv6 Small models, run by `ort`) was run on `warehouse_receipt_photo.jpg`. The tests in `tests/photo_reader` check this on every change.

**This sample is far too small to show how accurate the reader is on real US receipts.** It is one clean, flat, sharp photo of a Canadian receipt. Nothing here says how often item numbers and prices will be wrong on faded, creased or badly lit US receipts. The parent spec asks for 10 to 20 real receipts to be tried before photo import is built, and that has not been done.

- All six item numbers, all six prices, the line discount and the total were read, each price on the row of its item number. 49 lines of text were found.
- Names are less reliable than numbers: `KS ORG 2% 4L` was read as `KS 0RG 2% 4L`. On a second redacted photo from [Endle/beanbeaver](https://github.com/Endle/beanbeaver) (GPL-2.0, not kept here) `DOORDASH2X50` was read as `D00RDASH2X50`, while the three prices and the total that its source records were read correctly.
- The rows of asterisks Costco prints around some text are read badly, and the logo is read as `OSTCO`.
- A line and its price are separate lines of text. `12.99 H` was found a few pixels above `295619 KS BAGS 60`, and the discount `5.00- H` above the `TPD` line it belongs to, so pairing must use positions, not the order of the lines.

### Compared with RapidOCR

RapidOCR 3 was run on the same photo with the same two model files and the same settings (no shrinking, thresholds 0.2 and 0.45, unclip ratio 1.4, no line-orientation model). It found 50 lines and Corg 49. 44 had exactly the same text, including every item number, price and total, and confidences differed by at most 0.07. The differences:

- RapidOCR found one more "line", a stray asterisk read as `大` with confidence 0.36. Corg's score for that patch fell below the threshold.
- The logo's box differs by up to 43 pixels (`OSTCO` here, `CosTCo` there). Other boxes differ by at most 5 pixels.
- Four lines differ in spaces, asterisks or a redacted card number: `5.00- H` and `5.00-H`, `*END OF PRE-SCANNED ITEMS` and `**END OF PRE-SCANNED ITEMS****`.

They come from the steps Corg does itself, which are close to OpenCV's but not the same: Corg smooths when it shrinks the photo to 4000 pixels high and OpenCV does not; a line is cut out by blending four pixels, not sixteen; a text box is the smallest rectangle around a patch of pixels rather than around its traced outline, and is scored over slightly different pixels; and RapidOCR reads lines in batches padded to the widest, where Corg reads them one at a time. The JPEG decoders also differ.

### Tilted photos, and the Medium models

The photo was turned by 1, 3, 5, 10 and 15 degrees each way with ImageMagick and read again. A turned copy of a flat photo is kinder than a photo taken at an angle, which is also skewed and unevenly lit.

| Models | Tilt | Item numbers | Prices | Total |
| --- | --- | --- | --- | --- |
| Small | 0 to 15 degrees, both ways | 6 of 6 every time | 6 of 6 every time | read every time |
| Medium | 0 to 15 degrees, both ways | 6 of 6 every time | 6 of 6 every time | read every time |

The Medium models did no better on anything Corg needs, here or on the second photo. They read the rows of asterisks more completely and made the same `0RG` and `D00RDASH` mistakes. They are about four times larger to download (139 MB against 31 MB) and took several times longer on each photo. On this evidence there is no reason to move from Small, but this evidence cannot show how either does on a poor photo.

## Known gaps

- No PDF produced by Costco: neither "Print Receipt" output with Costco's styles nor the "Print Invoice" page of an online order.
- No real return receipt, from a warehouse or online. The one here is a guess.
- No real page for an order that is Ordered, Shipped or Cancelled, and none for an order list showing such orders. The one here is a guess.
- No US receipt photo, and none that is badly faded or creased. The one photo is Canadian, so it has HST and a `YYYY/MM/DD` date.
- No sample file for a service (fuel, car wash, membership fee), for fees on an online order, or for a Price Adjustment. The paper receipt of a fuel station is read (`src/import/photo.rs`), and its test in `tests/corg/photo_imports.rs` holds the layout and the reader's mistakes of one real US receipt, with made-up numbers. The photo is not kept here. A fuel receipt on costco.com, saved as a page or a PDF, is not read.
- The rebuilt receipt's item numbers and names are real Costco ones. Everything else uses item numbers from 9000000.
