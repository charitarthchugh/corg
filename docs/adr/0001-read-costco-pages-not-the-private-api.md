# Read Costco's pages, not its private API

The extension reads receipts and online orders from the pages Costco displays, and never calls the private GraphQL endpoint behind them. Nearly every similar project calls that endpoint because it is faster and returns structured data, but it is undocumented, can change without notice, and requires handling the user's Costco login token. We accept slower imports and parsers that break when the page layout changes.

## Consequences

- This does not make the extension compliant with Costco's terms of use, which also restrict scraping and software that interacts with the site. The extension tells users so, and warns more strongly before saving several purchases at once.
- Manual upload must always cover everything the extension can import, so the product still works if the extension stops working or is withdrawn.
