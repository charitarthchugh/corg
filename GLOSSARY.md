# Corg

A household's record of what it bought from Costco US, in a warehouse or online, and what it took back.

## Language

### People

**Household**:
The group of people who share one purchase history. Everyone in a household sees all of it.
_Avoid_: Account, family, group

**Membership**:
A Costco membership that a purchase or return was made on. A household can have several, and each has at most two Cardholders.
_Avoid_: Account, card

**Owner**:
The person who runs the installation: they manage people, settings and backups. The first person to set it up is the Owner.
_Avoid_: Admin

**Member**:
A person in the household who can see and change purchases and returns but not manage the installation. Unrelated to being a Cardholder: an Owner or a Member can be one, or neither.
_Avoid_: User, Costco member

**Cardholder**:
A person in the household whose name is on a Costco membership. A membership has at most two, and a person can be one on several memberships.
_Avoid_: Primary member, household member

**AI Client**:
A program that works with the household's purchases and returns for a person, through the tools of Corg's MCP server. It acts as the person who connected it.
_Avoid_: Agent, bot, chatbot

### Buying

**Purchase**:
Something the household bought from Costco in one transaction: either a Warehouse Purchase or an Online Order.
_Avoid_: Receipt, transaction

**Warehouse Purchase**:
A purchase made in person at a Costco warehouse.
_Avoid_: In-store order, receipt

**Online Order**:
A purchase placed on costco.com, identified by its order number.
_Avoid_: Web purchase, delivery

**Purchase Line**:
One item on a purchase, with its quantity and price.
_Avoid_: Item, entry

**Product**:
What Costco sells under an item number, shared by every purchase line for it.
_Avoid_: Item, SKU

**Category**:
The one kind of thing a product is, such as Food or Electronics. It belongs to the product, not to a purchase line.
_Avoid_: Tag, department

**Service**:
Something bought from Costco that cannot be kept or returned, such as fuel, a car wash or a membership fee.
_Avoid_: Non-item, fee

**Price Paid**:
What a purchase line cost after its discounts and its share of any order-wide discount, before tax, shipping and fees.
_Avoid_: Cost, total

**Kept**:
The state of purchased goods that the household received and has not returned. It does not claim they are still in the house.
_Avoid_: Have, owned, in stock

### Online order progress

**Ordered**:
Placed on costco.com but not yet shipped.
_Avoid_: Processing, pending

**Shipped**:
On its way to the household.
_Avoid_: In transit

**Delivered**:
Received by the household. An online purchase line becomes Kept at this point.
_Avoid_: Completed

**Cancelled**:
Called off before delivery. A cancelled line is never Kept or returned.
_Avoid_: Refunded

### Taking back

**Return**:
Goods taken back to Costco for a refund in one transaction, whether bought in a warehouse or online.
_Avoid_: Refund, return receipt

**Return Line**:
One item on a return. It is matched to the purchase line it came from only when a person confirms it.
_Avoid_: Refund item

**Suggested Match**:
A purchase line proposed as the origin of a return line, waiting for a person to confirm or change it.
_Avoid_: Automatic match

**Unmatched**:
A return line whose purchase line no person has confirmed yet, whether or not there is a suggested match. It does not change what is Kept.
_Avoid_: Orphaned, pending

**Price Adjustment**:
Money given back on goods the household keeps. It is not a return.
_Avoid_: Refund, partial return

### Evidence

**Document**:
A file a person gave Corg, kept as it was given: the receipt, order page or photo that a purchase or return was read from, or evidence added later. One purchase or return can have several, or none.
_Avoid_: Attachment, file, original

**Receipt**:
A document issued by Costco for a purchase or return. Never the purchase or return itself.
_Avoid_: Using it to mean Purchase

**Needs Review**:
The state of an imported purchase or return that a person must check before it counts, because its lines do not add up to the printed total or it was read from a photo.
_Avoid_: Draft, failed import

**Trash**:
Where deleted purchases and returns stay for 30 days before they are permanently removed with their documents. Nothing in it counts as Kept or returned.
_Avoid_: Archive
