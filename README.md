# Corg

A self-hosted record, shared by one household, of what it bought from Costco US and what it took back.

Corg is at an early stage. So far you can set up an installation, sign in and sign out. The Owner can also add people to the household as Members, remove their access, name the household in the settings, and download the photo-reading models. Once the models are installed, anyone in the household can import a photo of a paper receipt.

After signing in you see the dashboard. It shows what is waiting for a person: what Needs Review, the Unmatched return lines, and the lines of Online Orders that are still Ordered or Shipped. It adds up the Price Paid, the refunds and the Price Adjustments of this month and this year, counts what is Kept, and lists the newest purchases and returns. Anything that Needs Review or is in Trash is left out of the totals. A new installation shows the first steps there instead. The same figures are at `GET /api/dashboard`.

The web UI follows the GNOME Human Interface Guidelines: a sidebar of destinations, a header bar with the page's title and main action, and lists, tables and forms in the libadwaita style. People and Settings are in the sidebar only for the Owner. It is light or dark with your system, or as you choose under Style at the foot of the sidebar, which your browser remembers. On a narrow screen the sidebar opens from the button in the header bar. Nothing is loaded from another site. See [ADR 0006](docs/adr/0006-follow-the-gnome-hig-in-the-web-ui.md).

Everyone in the household can record its Costco memberships and say which people in the household are the Cardholders on each: two at most, and a person can be on several memberships. Removing a person from the household takes them off their memberships. Everyone can also record a Warehouse Purchase by hand with its purchase lines, tax and total. The warehouse is chosen from a list that narrows as you type a city, a state or a warehouse number: the warehouses the household has bought in come first, then every Costco US warehouse. A warehouse that is not in the list can be typed as it is. The list is part of Corg and is rebuilt from costco.com's public warehouse pages with `scripts/update-warehouses.mjs`. They can all browse the purchases, newest first, open one and correct it, and a purchase stays when the person who added it is removed. Purchase lines with the same Costco item number share one product, and the product's page shows every purchase line for it, with its price and its Price Paid.

A purchase line can have a discount, and a purchase can have an order-wide discount. Corg shows each line's Price Paid: what it cost after its own discount and its share of the order-wide discount, before tax and, on an Online Order, before shipping and fees. The order-wide discount is shared in proportion to what each line cost after its own discount. Each share is rounded down to a whole cent, and the cents left over go one each to the lines that lost the largest fraction of a cent, the earlier line first when two lost the same, so the shares always add up to the discount exactly. A discount larger than what it applies to is refused.

A Cancelled quantity is not charged, so it takes no share of the order-wide discount and its Price Paid is zero. A line that is partly Cancelled counts, and shares, in proportion to its quantity that is not Cancelled: of a line of 3 for $30.00 with 1 Cancelled, $20.00 counts. Where that proportion does not come to a whole cent, it is rounded to the nearest cent, a half cent up. Cancelling can leave less charged than the order-wide discount; the discount shared is then only as much as was charged, so no Price Paid falls below zero.

On a product's page, anyone in the household can correct its name, which keeps the text printed on the receipt beside it, give it one category, and mark it as a service, such as fuel, a car wash or a membership fee. Each change applies to every purchase line for the product. Categories are added and renamed under Categories.

They can also record an Online Order by its order number, with its purchase lines, shipping, fees, tax and total. Corg refuses a second purchase with the same order number and points to the first. Each line of an Online Order is Ordered, Shipped, Delivered or Cancelled, and its quantity can be divided between these for a split shipment. Anyone can change a line's progress, also to put right progress set by mistake. Online Orders appear in the list of purchases with their order number, where a Warehouse Purchase shows its warehouse.

An Online Order can be corrected like a Warehouse Purchase: its order number, date, membership, lines, discount, shipping, fees, tax and total. A line that stays keeps its progress. When its quantity is corrected, a line that was wholly at one stage stays wholly there; otherwise what is added is Ordered, and what is taken away comes first from what is Ordered, then Shipped, then Cancelled, and last from what is Delivered. A purchase line's item number cannot be corrected, and the line cannot be removed or made smaller than what was returned, while return lines have a confirmed match to it: undo the matches first.

Anyone in the household can record a return by hand: its date, its membership, its return lines with their item number, quantity and refund, and the refund total. A return line starts Unmatched and changes nothing. On the return's page, a person chooses the purchase line its goods came from and confirms the match, and what is Kept on that purchase line goes down by the returned quantity. Corg helps with a Suggested Match: see [Suggested Matches](#suggested-matches). The lines of one return can come from several purchases, and part of a purchase line can be returned while the rest stays Kept. Corg refuses a match to a purchase line of another product, for more than was received and not already returned, for a service, for goods that were Cancelled or not yet Delivered, and for a purchase that still Needs Review. A confirmed match can be undone, which makes the return line Unmatched again. Under Returns, a list shows every Unmatched return line. While a purchase line has confirmed return lines, it cannot be removed, its item number cannot be corrected, and its quantity, or what is Delivered of it, cannot be corrected to less than was returned: undo the matches first.

A return can be corrected from its page: its date, membership, return lines and refund total, also an imported one that Needs Review. A return line that stays keeps its match. Corg refuses a correction that would leave a confirmed match it would not have allowed, such as another item number or a larger quantity than the purchase line has left, and says to undo the match first.

Under Kept, everyone sees the goods the household received and has not returned: each product with the quantity Kept and the purchase lines behind it. What is on confirmed return lines is taken off. Warehouse goods count as soon as they are purchased, and online goods once they are Delivered. Services and Cancelled lines never count. Kept is worked out from the purchases, so correcting a purchase or a line's progress changes it at once.

On a purchase's page, anyone can record a Price Adjustment against a purchase line: money Costco gave back on goods the household keeps, with its date and amount. It is not a return, so it never changes what is Kept. Price Paid stays what the line cost, and the line's Price Adjustments are shown beside it. Adjustments that would total more than the line's Price Paid are refused, and so is correcting a purchase so that a line costs less than its adjustments. A Price Adjustment can be corrected or removed.

Anyone in the household can attach documents to a purchase or a return as evidence: PDFs, photos and screenshots. A document must be a PDF, a JPEG or a PNG of at most 20 MB, and Corg judges that by the contents of the file, not its name. Everyone signed in can view a document in the browser, download it exactly as it was attached, and remove one attached by mistake. An imported purchase or return remembers the document it was read from, and an Online Order that later imports changed remembers the newest of those. Corg refuses to remove that document while the purchase or return exists, and says to delete the purchase or return. What was imported before Corg remembered this points to no document. Corg never deletes the file of a document: the file of a removed document moves to the holding folder. See [Where the data is](#where-the-data-is).

Anyone in the household can make Corg read an imported purchase or return again from the document it was read from, for example after a newer version of Corg reads that kind of document better. Its page offers this under Read Again. The new reading replaces what is recorded: the date, the warehouse or the order details, the lines with their discounts, the tax and the total, and for an Online Order the progress of each line. Corrections that people made by hand are lost. Return lines with a confirmed match to the purchase become Unmatched, and its Price Adjustments are removed. A return in Trash that had a confirmed match to the purchase comes back without that match when you restore it. A return that is read again has all its return lines Unmatched, and a purchase in Trash that one of them had a confirmed match to comes back without that match when you restore it. Corg first says what will go, with the number of confirmed matches, of matches of what is in Trash and of Price Adjustments, and changes nothing until you accept. There is no undo. Products keep their names, their categories and their service mark, and the document does not change. Whether the result Needs Review follows the rules of an import: it does when it was read from a photo or does not add up to the printed total, and not otherwise. If the document can no longer be read, or reads with another receipt number or order number, or as a return where a purchase is recorded or the reverse, Corg changes nothing and says what it found. A purchase or return that was entered by hand, is in Trash, or was imported before Corg remembered its document cannot be read again. In the API, `POST /api/purchases/{id}/read-again` and `POST /api/returns/{id}/read-again` answer with what will go, and read again with `?accept=true`.

Anyone in the household can delete a purchase or a return from its page. It moves to Trash, where nothing on it counts as Kept or returned: deleting a return puts its goods back in Kept. Deleting a purchase that return lines have a confirmed match to makes those lines Unmatched, and Corg warns and asks first. Trash lists what is in it and when each will be permanently removed, which is 30 days after it was deleted. Until then it can be restored with its documents. The confirmed matches come back with it if they are still valid, and Corg says which return lines stay Unmatched because theirs are not. After the 30 days Corg permanently removes the purchase or return and moves the files of its documents to the holding folder, also when it was not running at that moment: it catches up when it starts. Importing a receipt or an Online Order, or recording an Online Order by hand, whose purchase is in Trash records nothing and offers to restore that purchase. The same goes for the receipt of a return whose return is in Trash.

The Owner can create a backup of all records and documents under Settings, and restore it into a new installation. See [Back up and restore](#back-up-and-restore).

Under Import, anyone in the household can upload the receipt of a Warehouse Purchase or the details of an Online Order instead of typing it, or a photo of a paper receipt. See [Import a receipt](#import-a-receipt), [Import a photo of a receipt](#import-a-photo-of-a-receipt) and [Import an Online Order](#import-an-online-order).

With the browser extension, anyone in the household can save the receipt or order they are viewing on costco.com with one click, instead of saving the page and uploading it. See [The browser extension](#the-browser-extension).

Corg is also an MCP server, so anyone in the household can let an AI client work with its purchases and returns. See [AI clients](#ai-clients).

## Suggested Matches

For an Unmatched return line, Corg proposes the purchase line its goods most likely came from. The return's page starts on it, and the list of Unmatched return lines shows it. A suggestion is only a proposal: the return line stays Unmatched, and what is Kept does not change, until a person confirms it or chooses another purchase line.

A purchase line can be suggested when all of these hold:

- it is for the same product as the return line, by item number
- its purchase was made on or before the date of the return
- at least the return line's quantity is still Kept on it, so goods already returned, not yet Delivered, Cancelled or on a purchase that Needs Review are left out, and so are services

When several purchase lines qualify, Corg suggests the one from the newest purchase. If two purchases have the same date, it takes the one recorded later, and on one purchase the line that comes first. The suggestion is worked out each time it is shown, so the same records always give the same suggestion, and it changes when the records do. Two Unmatched return lines can be offered the same purchase line; once one is confirmed, the other gets a new suggestion or none.

## Install it

Corg runs in Docker, on SQLite or on Postgres. SQLite needs nothing else and is the one to use if you have no reason for Postgres. Both keep the same records, and a backup moves an installation from one to the other: see [Back up and restore](#back-up-and-restore).

The commands here build Corg from this repository. Get the repository first, and run the commands in its folder:

```sh
git clone https://github.com/charitarthchugh/corg.git
cd corg
```

The first build takes some minutes.

Each release also publishes an image, `ghcr.io/charitarthchugh/corg`, with the version as its tag, such as `ghcr.io/charitarthchugh/corg:0.1.0`. A release that is not a pre-release is also `latest`. To use the image and not build one, leave out `docker build` and `--build`, and put the name of the image in place of `corg` at the end of `docker run`, or after `image:` in the compose file, where you also remove the line `build: .`. While the repository is private, sign in first with `docker login ghcr.io`.

### With SQLite

With Docker Compose, which uses [`compose.yaml`](compose.yaml):

```sh
docker compose up --detach --build
```

Or with Docker alone:

```sh
docker build --tag corg .
docker run --detach --name corg --restart unless-stopped --publish 127.0.0.1:3000:3000 --volume corg-data:/data corg
```

The database and the documents are in the `corg-data` volume.

### With Postgres

With Docker Compose, which uses [`compose.postgres.yaml`](compose.postgres.yaml). It starts Corg and a Postgres 18 server. First choose a password for the database and put it in a file named `.env` in this folder. Use letters and digits only, because the password becomes part of a URL:

```sh
echo "POSTGRES_PASSWORD=<your password>" > .env
docker compose --file compose.postgres.yaml up --detach --build
```

The records are in the `corg-postgres` volume. The documents and the photo-reading models are not in the database: they are in the `corg-data` volume. Keep both volumes.

Or with Docker alone, when you have a Postgres server already. Make an empty database on it and give Corg its URL:

```sh
docker build --tag corg .
docker run --detach --name corg --restart unless-stopped --publish 127.0.0.1:3000:3000 --volume corg-data:/data \
  --env CORG_DATABASE_URL=postgres://user:password@host/database corg
```

`host` is the address of the Postgres server as the container sees it, which is not `localhost`.

### Set it up

Open <http://localhost:3000> and create your sign-in. The first person to do this becomes the Owner, and setup then closes for good, so do it before letting anyone else reach the installation.

Once signed in, the Owner adds everyone else under People. A Member signs in with the name and password the Owner chose for them. Removing a person signs them out everywhere at once.

To use another port on your machine, set `CORG_PORT` for Docker Compose, for example `CORG_PORT=8080 docker compose up --detach`, or change the first number after `--publish`.

As installed here, only the machine that runs Docker reaches Corg. To reach it from other devices, put a reverse proxy that provides HTTPS in front of it and set `CORG_SECURE_COOKIES=true`: add it under `environment` in the compose file, or as `--env CORG_SECURE_COOKIES=true`. The other settings are under [Settings](#settings).

### Upgrade it

Create a backup under Settings first and download it. Then get the new version and build it again:

```sh
git pull
docker compose up --detach --build
```

With Postgres, add `--file compose.postgres.yaml` after `docker compose`, and dump the database before you upgrade, because Corg cannot copy a Postgres database before it changes it:

```sh
docker compose --file compose.postgres.yaml exec postgres pg_dump --username corg corg > corg-before-upgrade.sql
```

On SQLite, Corg copies the database itself before it changes it: see [Where the data is](#where-the-data-is).

### Stop it

`docker compose down` stops Corg and keeps the volumes. Do not add `--volumes`: that deletes the database and the documents.

## Import a receipt

On costco.com, open Orders and Purchases, choose Warehouse, and open a receipt with View Receipt. Then either save the page with the receipt open, or choose Print Receipt and save it as a PDF. Upload that file under Import and choose the membership the purchase was made on.

Corg reads the warehouse, the date, the purchase lines, the tax and the total, and records a Warehouse Purchase. A discount printed under a line, such as `/ 5331 4.00-`, is taken off the purchase line for the item it names. The file is kept as a document of the purchase, so you can check what was read.

If the purchase lines do not add up to the printed subtotal and total, the purchase Needs Review. It says what the difference is, and it does not count towards Kept. Everything that Needs Review is listed under Needs Review. Open a purchase there, correct it if it was read wrongly, and approve it: from then on it counts. Correcting alone does not approve it.

Corg recognises a receipt by the number under its barcode. Importing the same receipt again, as a page or as a PDF, opens the purchase it already has and changes nothing, so corrections stay.

Corg recognises the receipt of a return made in a warehouse by itself, and records a return instead: its date, its return lines with what was given back for each, and the refund total with the tax. The file is kept as a document of the return. Every return line starts Unmatched, so the return changes nothing about what is Kept until a person confirms where its goods came from. A return that does not add up to its printed total Needs Review: it is listed under Needs Review, and its return lines cannot be matched until someone approves it. Importing the same return receipt again opens the return Corg already has. No real return receipt was available, so the layout Corg reads is a guess: a purchase receipt with a minus after every amount.

If Corg cannot read a file, it says why and offers to record the purchase by hand.

## Import a photo of a receipt

Photograph the paper receipt of a Warehouse Purchase, or of a return made in a warehouse, and upload the photo under Import. Lay the receipt flat and get all of it in the picture, in good light. The photo must be a JPEG or a PNG of at most 20 MB. Corg refuses a HEIC photo, which is what an iPhone takes by default, and says how to convert it to a JPEG.

Corg reads the photo on your own server: it is never sent anywhere else. It pairs each item number and name with the price printed on the same row, by where they are on the receipt, so a receipt photographed at a tilt is still read row by row. From those rows it records a purchase or a return as it does from a receipt saved from costco.com, and keeps the photo as its document.

Everything read from a photo Needs Review, even when its lines add up to the printed total: a misread digit can still add up. It does not count until someone approves it. While it Needs Review, its page shows the photo beside the lines that were read, so you can check them against it, correct what is wrong and approve it.

A photo does not always show the warehouse or the number under the barcode. Without the warehouse, the purchase is recorded without one. Without the number, Corg cannot recognise the receipt if it is imported again, and says so. Corg has only been tried on one real photo of a receipt, from Costco Canada, and no real return receipt was available.

Reading photos needs the [photo-reading models](#photo-reading-models). Until the Owner has downloaded them, the Import page says that photo reading is not set up, and a photo is refused with that message. You can still record the purchase by hand and attach the photo to it as a document.

A saved page comes from outside, so Corg never runs it or shows it as a page. Before keeping it, Corg removes its scripts and comments, its fields and attributes named after a login token or other credential, and every value given under such a name, whether in an address (`?access_token=...`), in JSON (`"idToken": "..."`) or as `name=value` in an attribute or in the text. It also removes anything shaped like a login token. A credential with neither a telling name nor a telling shape cannot be told from other text, so do not share a kept page as if it were clean. Viewing the document shows the page's source as plain text.

The PDFs Corg was tested on are browser prints of sample pages, not PDFs that Costco produced. If a real one is read wrongly, the purchase will usually Need Review because it does not add up.

## Import an Online Order

On costco.com, open Orders and Purchases, choose Online, and open an order with View Order Details. Then either save that page, or print it and save it as a PDF. Upload that file under Import and choose the membership the order was placed on. A list of orders cannot be imported: open the order first.

Corg reads the order number, the order date, the purchase lines, the discount on the order, shipping, fees, tax and the total, and records an Online Order. Each purchase line gets the progress of the shipment it is printed in: Ordered, Shipped, Delivered or Cancelled. The file is kept as a document of the order.

An order adds up when its lines that are not Cancelled give the printed subtotal, and the subtotal less the discount, with shipping, fees and tax, gives the printed total. An order that does not add up Needs Review, like a receipt. So does an order with a line whose progress the document does not say in words Corg knows: that line is recorded as Ordered.

Corg recognises an order by its order number, also one that was recorded by hand. Importing it again never records a second order. It moves the progress of its lines on as far as the new document says, keeps that document with the order, and says which lines it changed. It changes nothing else: not the lines, the amounts or an approval.

Progress is never moved back. What is Ordered can become Shipped, Delivered or Cancelled, what is Shipped can become Delivered or Cancelled, and what is Delivered or Cancelled stays so. If someone set a line's progress by hand and the document is behind it, the line stays as it is and Corg says so. If the document is further on, the line moves on and Corg says what it was before. Corg also says where the document's lines or total differ from what is recorded, and leaves those as they are.

Only the page of a delivered order follows a real costco.com page. How Costco words a shipment that is Ordered, Shipped or Cancelled, a fee, or a discount is a guess, so check the progress of the first orders you import. A line whose name is long enough to wrap in a PDF may get only the end of its name.

## The browser extension

The extension saves the warehouse receipt, return receipt or Online Order that costco.com is showing you. It sends the page to your installation, where it goes through the same import as an upload: the same records, the same Needs Review, the same recognition of something imported before. Everything it can save, you can also save yourself and upload under Import.

**The extension may not comply with Costco's terms of use**, which restrict software that reads the site. It says so before first use and does nothing until you accept. Corg works without it.

What it does and does not do:

- It reads a page only when you press Save this page, or start saving several purchases, and only the tab you pressed its button on.
- It sends only the receipt or the order: its text and the shape of its tables. The rest of the page is left out, and so are all scripts, fields, links, pictures and attributes. Of an order it also leaves out the address, contact details, payment method and membership number.
- It never reads or sends your Costco login token, cookies or the site's stored data, and it never calls Costco's private API or anything else of Costco's.
- It asks for three permissions: the tab you use it on (`activeTab`), running the capture in that tab (`scripting`), and keeping its connection (`storage`). When you connect, the browser asks to let it reach your installation's address. That is the only site it can reach: it has no access to costco.com beyond the tab you press Save on.

### Install it

The extension is the `extension` folder of this repository. It is not in a browser store. In a Chromium-based browser such as Chrome, Edge or Chromium:

1. Download this repository and unpack it, or clone it.
2. Open `chrome://extensions` and switch on Developer mode.
3. Choose Load unpacked and pick the `extension` folder.
4. Pin Corg to the toolbar so its button is at hand.

It has only been tried in Chromium. It has no build step: the browser runs the files as they are.

### Connect it

1. In Corg, open Browser extension, give the connection a name, such as the browser it is for, and make it. Corg shows a connection code once.
2. Press the extension's button, read the notice and accept it.
3. Enter your installation's address, such as `http://localhost:3000`, and the connection code, and press Connect. Allow the extension to reach that address when the browser asks.

The extension saves pages as the person who made the connection. A connection code can save pages and nothing else: it cannot read the household's purchases. It is not your password, and Corg keeps only a hash of it.

To revoke access, open Browser extension in Corg and revoke the connection. The extension stops working at once. Removing a person revokes their connections too. Disconnecting in the extension only makes that browser forget the code.

### Save a page

On costco.com, open Orders and Purchases. Open a receipt with View Receipt, or an order with View Order Details, then press the extension's button and Save this page. If the household has several memberships, choose the one it was bought on first.

The extension lists what it saved from this browser. Each save is Saved, Needs Review or Failed, with a link to the purchase or return in Corg, or to entering it by hand when Corg could not read it. Something that is in Trash is not saved again: the extension says so and links to Trash. A page with only a list of purchases or orders is not saved this way: open one first, or save several at once.

### Save several purchases at once

To bring in older history, open Orders and Purchases on costco.com and choose Warehouse or Online, so that the page lists the purchases you want. Press the extension's button and choose Save several purchases from a list. A window opens with the purchases the page lists. Choose the ones to save. What this browser saved before is marked Saved before and is not chosen, though you can choose it again.

**This is riskier than saving one page.** The extension opens each chosen purchase on the Costco page for you, by pressing the page's own View Receipt or View Order Details, which is automated use of the site and easier for Costco to notice. Costco could limit or close your Costco account. The window says so, and nothing is opened until you accept that warning. The acceptance counts for one save: the next one, a retry included, asks again.

While it runs:

- Purchases are opened one at a time, with a pause of five seconds after each. Each is saved exactly as Save this page saves it, then closed again.
- It runs only while the Costco page and the window are both open. If you close or leave the Costco page, nothing more is opened.
- Stop ends it after the purchase that is open. What was saved already stays in Corg.
- Each purchase shows Saved, Needs Review or Failed, with a link to it in Corg. What failed, or was not reached, stays chosen: accept the warning again and save again to retry it.
- A purchase Corg already has is not saved twice: Corg recognises it, as it does for an upload.

It still reads only what the page displays and still never calls Costco's private API. It needs no further permission. The list is read as the page shows it, so to save purchases from another period, choose the period on the Costco page and press Read the list again. Opening purchases this way has only been tried on the sample pages, not on costco.com itself.

## AI clients

Corg is an MCP server at `/mcp`, on the same address and port as the pages. An AI client that speaks MCP over HTTP can read and record the household's purchases and returns there, through tools. Each tool does what the API does for a Member, with the same rules, and answers with the same JSON.

### Connect one

1. In Corg, open AI Clients, give the connection a name, such as the name of the AI client, and make it. Corg shows a connection code once.
2. In the AI client, add an MCP server over HTTP (Streamable HTTP). Its address is the address of your installation followed by `/mcp`, such as `http://localhost:3000/mcp`.
3. Have the client send the connection code as a Bearer credential, in the `Authorization` header.

Many clients read a configuration such as this one, which is the `.mcp.json` of Claude Code:

```json
{
  "mcpServers": {
    "corg": {
      "type": "http",
      "url": "http://localhost:3000/mcp",
      "headers": {
        "Authorization": "Bearer YOUR_CONNECTION_CODE"
      }
    }
  }
}
```

In Claude Code, the same from the command line:

```sh
claude mcp add --transport http corg http://localhost:3000/mcp \
  --header "Authorization: Bearer YOUR_CONNECTION_CODE"
```

The AI client works as the person who made the connection: a purchase or return it records shows that person as who added it. A connection code is not your password, and Corg keeps only a hash of it. It opens `/mcp` and nothing else: not the pages and not the API. A code made for the browser extension does not work for an AI client, and a code made for an AI client does not work for the extension. Anyone who has the code can use the tools, so keep it as you keep a password, and reach Corg over HTTPS when the AI client is not on the same machine.

To revoke access, open AI Clients in Corg and revoke the connection. The AI client is refused from its next request. Removing a person revokes their connections too. A connection is in a backup, so a connected AI client stays connected after a restore.

### What the tools do

- Show the dashboard, what is Kept, and the Costco warehouses.
- List the memberships with their Cardholders, add and rename a membership, and put a Cardholder on one.
- List and show purchases, record and correct a Warehouse Purchase or an Online Order, and set the progress of a line of an Online Order.
- Show a product and change its name, category or service mark. List, add and rename categories.
- List and show returns, record and correct one, list the Unmatched return lines with their Suggested Matches, and confirm or undo a match.
- Record and correct a Price Adjustment.
- List the documents of a purchase or return, and attach a PDF, a JPEG or a PNG to one.
- Import a saved page, a PDF or a photo, as under Import.
- List what Needs Review, and approve a purchase or a return.
- Delete a purchase or a return, which moves it to Trash. List Trash, and restore a purchase or a return from it.

Each tool has a description and a schema of its arguments, which the AI client reads. Amounts are whole cents. A file goes to a tool as base64. The tools that only read are marked as read-only, so a client can ask you before it uses one of the others.

### What the tools cannot do

- Nothing that only the Owner does: people, settings, backup and restore, the photo-reading models.
- Permanently remove a purchase or a return, or empty Trash. Nothing that signs in with a connection code can, the browser extension included. What is in Trash is permanently removed only by Corg, 30 days after it was deleted.
- Take a Cardholder off a membership, or remove a Price Adjustment. Neither goes to Trash, so a person does these in Corg.
- Remove a document, or read the content of one.
- Read a purchase or return again from its document.
- Make, see or revoke connections.

There is no tool for any of these, and no argument of another tool reaches them. Corg also tells the AI client, when it connects, that it is not permitted to do them. An AI client can still record something wrong, correct a purchase to the wrong values or approve what it should not. Deleting goes to Trash, and a backup holds the rest: see [Back up and restore](#back-up-and-restore).

Corg speaks revision 2026-07-28 of MCP and also answers clients of the earlier revisions, which open with a handshake. It keeps no session and never sends a client anything it did not ask for. Corg refuses a request to `/mcp` that a page of another site sent. See [ADR 0008](docs/adr/0008-serve-mcp-with-the-official-rust-sdk.md).

## Photo-reading models

Corg reads photos of paper receipts on your own server. The models for this do not come with Corg. After creating the Owner's sign-in, setup offers to download them and shows the size first, about 31 MB. You can skip this and finish setup: the Owner can start the download later under Settings, which also show whether the models are installed. Only the Owner can start it.

Corg downloads one fixed version of the PP-OCRv6 Small models from `huggingface.co` and checks every file against a known checksum. A file that does not match is deleted and never used. If the download fails or is interrupted, start it again from the same page. Files that already arrived whole are not downloaded again.

The models are kept in the `photo-models` folder of the data folder, so they survive restarts and upgrades.

## Back up and restore

Under Settings, the Owner can create and download a backup: one ZIP file with all the household's records and documents, as they are at the moment it is created. That includes what is in Trash, and the names and password hashes of the people. A backup contains your household's private data, so keep it somewhere only you can reach. Members cannot create one.

To restore a backup, start a new, empty installation and choose "Restore a backup" on its setup page, in place of creating an Owner. Everything in the backup is put into the new installation, and everyone signs in with the name and password they had. A browser extension or an AI client that was connected stays connected. Corg refuses to restore into an installation that is already set up, so a restore never overwrites data.

A backup does not depend on the database. One made on SQLite restores on Postgres and the other way round, which is also how to move an installation between them: create a backup, start a new installation with the other `CORG_DATABASE_URL` and an empty data folder, and restore the backup there.

The photo-reading models are not in a backup. After restoring, the Owner downloads them again under Settings. The holding folder and the copies of the database are not in a backup either: see [Where the data is](#where-the-data-is).

A backup records its format version. Corg refuses a backup with a version it does not know, and one that is damaged or incomplete, and says which. A refused restore changes nothing: the installation is still new, and you can try another file.

Anyone who can reach a new installation can offer it a backup, so a restore takes in only so much. A backup larger than `CORG_MAX_RESTORE_MB` (4096, which is 4 GB, unless you set it) is refused, and so is one whose documents unpack into more than that. Corg also refuses a backup whose records are larger than 128 MB, and one with a document larger than the 20 MB a document can be or larger than its record says. Each refusal says which it was.

If a reverse proxy is in front of Corg, let it pass a request as large as your backup when you restore.

## Where the data is

The documents are kept in the `documents` folder of the data folder, one file each under a name Corg chooses. That includes the files purchases were imported from. Corg says that an import or an attached document worked only after the file is whole on the disk.

Corg never deletes the file of a document. When a document is removed, or its purchase or return is permanently removed from Trash, the file moves to the holding folder: the `removed-documents` folder of the data folder. The file keeps the name Corg chose, with an ending for its kind, such as `.pdf`. Nothing empties the holding folder, and Corg has no page for it yet. To destroy a file, for privacy or for space, delete it from the holding folder by hand. The holding folder is not in a backup.

A newer Corg changes the database of an older one when it starts: it runs a migration. Before that, Corg copies a SQLite database to the `database-copies` folder of the data folder, and keeps the last three copies. If it cannot make the copy, it does not start and changes nothing. To go back to a copy, stop Corg, put the copy in place of the database, and start the version of Corg that you used before.

Corg cannot copy a Postgres database. Before you upgrade Corg on Postgres, dump the database, for example with `pg_dump`. Corg logs that a migration will run before it runs it.

When Corg starts, it looks for each document whose file is missing from the `documents` folder, and for each file there that no document has. It lists them in the log and, for the Owner, under Settings. It repairs and deletes nothing. To repair a document, put its file back under its name and start Corg again.

In Docker, the documents are in the `corg-data` volume, and so is a SQLite database. A Postgres database from `compose.postgres.yaml` is in the `corg-postgres` volume. The volumes survive restarts and replacing the containers.

To reach Corg from other devices, put it behind a reverse proxy that provides HTTPS and set `CORG_SECURE_COOKIES=true`.

## Run it from source

You need a current stable [Rust toolchain](https://rustup.rs) and a C and C++ compiler.

```sh
cargo run
```

## Read a photo of a receipt

Corg reads photos on its own machine with PaddleOCR's PP-OCRv6 Small models, run by ONNX Runtime. To see what the photo reader finds on a JPEG or PNG before Corg makes a purchase of it, run it from the command line:

```sh
cargo run --release -- read-photo tests/samples/costco/warehouse_receipt_photo.jpg
```

It uses the models the Owner downloaded, in the data folder. Without an installation, download the same models to a folder of your own (about 31 MB) and name it in `CORG_PHOTO_MODELS`:

```sh
scripts/download-photo-models.sh photo-models
CORG_PHOTO_MODELS=photo-models cargo run --release -- read-photo tests/samples/costco/warehouse_receipt_photo.jpg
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
| `CORG_DATA_DIR` | `data` | The folder for data that is not in the database: the documents, the holding folder, the photo-reading models and the copies of a SQLite database. |
| `CORG_LISTEN` | `127.0.0.1:3000` | The address and port to listen on. |
| `CORG_SECURE_COOKIES` | `false` | Set to `true` when people reach Corg over HTTPS. Signing in then stops working over plain HTTP. |
| `CORG_MAX_RESTORE_MB` | `4096` | The largest backup that is restored, in megabytes. Raise it if your backup is larger. |
| `CORG_PHOTO_MODELS` | not set | For developers: a folder of photo-reading models for `corg read-photo` to use in place of the installation's. |
| `RUST_LOG` | `info` | How much to log. |

The Docker image sets `CORG_DATABASE_URL` to `sqlite:///data/corg.db?mode=rwc`, `CORG_DATA_DIR` to `/data` and `CORG_LISTEN` to `0.0.0.0:3000`.

Changing `CORG_DATABASE_URL` or `CORG_DATA_DIR` does not move existing data. To move an installation to another database, see [Back up and restore](#back-up-and-restore). If you copy the files yourself instead, the database and the documents in the data folder belong together: copy both.

If a reverse proxy is in front of Corg, let it pass requests of at least 21 MB, or large documents are refused before they reach Corg. An AI client sends a document as base64, which is a third longer: let requests to `/mcp` be at least 28 MB if AI clients attach or import large documents.

## Test it

One script runs what every push is checked with: the format, the lints, the glossary check, the tests on SQLite and the extension's smoke test. With `--postgres` it also runs the tests on Postgres, which needs Docker.

```sh
scripts/check.sh
scripts/check.sh --postgres
```

To run the fast part of it (format, lints and glossary check) before every commit, turn on the hook in `.githooks` once in your clone:

```sh
git config core.hooksPath .githooks
```

The glossary check, `scripts/check-glossary.pl`, fails when text that people read in `src/`, `templates/` or `extension/` uses a word that `GLOSSARY.md` says to avoid. Where such a word is the right one, as in "item number", `scripts/glossary-allowances.txt` says so.

The rest of this section is the parts of it, and what it leaves out. The tests run on SQLite unless they are given a Postgres server:

```sh
cargo test
```

To run the same tests on Postgres, which needs Docker:

```sh
scripts/test-postgres.sh
```

It starts a throwaway Postgres server on port 5433, runs `cargo test` against it and stops it. Each test creates its own database there and drops it when it ends, and the script fails if any is left behind. Set `CORG_TEST_POSTGRES_PORT` to use another port. To use a server of your own, set `CORG_TEST_POSTGRES_URL` to it and run `cargo test`: the tests run many installations at once, so give it `max_connections=500` and, in Docker, `--shm-size=1g`.

The parsers are tested on the Costco pages, PDFs and photo in `tests/samples/costco`. Its `README.md` says where each came from and what is missing. After changing a page there, print its PDF again with `scripts/print-samples.sh`, which needs Chromium.

The photo reader has its own tests, which run the real models on the sample photo. They need the downloaded models, so `cargo test` alone skips them:

```sh
scripts/download-photo-models.sh photo-models
CORG_PHOTO_MODELS=photo-models cargo test --test photo_reader -- --ignored
```

The browser extension has a smoke test, which needs Node.js 20 or newer. It captures the sample pages as the extension would, with made-up credentials planted in them, checks that none gets into a capture, and saves the captures to a Corg built from the source. It also saves several purchases from the sample lists, with the test standing in for the Costco page. It never contacts costco.com:

```sh
scripts/test-extension.sh
```

To test the Docker image, and that it can read a photo:

```sh
docker build --tag corg .
scripts/test-image.sh corg photo-models
```

Every push runs `scripts/check.sh --postgres`, the photo reader's tests and the test of the Docker image. Publishing a release on GitHub runs the same test of the image and then pushes the image to `ghcr.io`: see `.github/workflows/release.yml`.

## License

Corg is under the [MIT License](LICENSE).
