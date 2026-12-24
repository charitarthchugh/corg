// The part of saving several purchases that happens in the Costco tab. The
// extension runs this in the tab a person pressed its button on. It reads
// the list the page displays, and opens and closes one purchase the way a
// person does: by pressing the page's own View Receipt or View Order
// Details. It sends nothing, calls nothing of Costco's, and never touches
// where the site keeps a login.
(() => {
  const host = location.hostname.toLowerCase();
  const onCostco = host === 'costco.com' || host.endsWith('.costco.com');

  const DATE = /\b\d{1,2}\/\d{1,2}\/\d{4}\b/;
  const AMOUNT = /\$[\d,]+\.\d{2}/;
  const words = (element) => (element?.textContent ?? '').replace(/\s+/g, ' ').trim();
  const found = (pattern, text) => pattern.exec(text)?.[0];

  // A warehouse purchase is listed with a View Receipt button that names
  // the number under the receipt's barcode.
  const receiptButtons = () => [...document.querySelectorAll('button[automation-id="ViewInWareHouseReciept"]')];
  const receiptNumber = (button) => /^viewRecieptBtn_(\w+)$/.exec(button.getAttribute('aria-describedby') ?? '')?.[1];
  const receiptButton = (number) => receiptButtons().find((button) => receiptNumber(button) === number);
  const receipt = () => document.querySelector('#dataToPrint');

  // An online order is listed with a link to its details, named after its
  // order number.
  const orderLinks = () => [...document.querySelectorAll('a[id^="orderNumber_"]')];
  const orderNumber = (link) => /^orderNumber_(\w+)$/.exec(link.id)?.[1];
  const orderLink = (number) => orderLinks().find((link) => orderNumber(link) === number);

  /**
   * The purchases the page lists, or why there are none. The kind of each
   * is named as Corg names it: 'warehouse' or 'online'.
   */
  function list() {
    if (!onCostco) {
      return { ok: false, message: 'This is not a page on costco.com, so there are no purchases to save.' };
    }
    const purchases = [];
    for (const button of receiptButtons()) {
      const number = receiptNumber(button);
      if (!number) continue;
      const card = words(document.getElementById(`viewRecieptBtn_${number}`));
      const label = ['Warehouse Purchase', found(DATE, card), found(AMOUNT, card)].filter(Boolean).join(', ');
      purchases.push({ key: `warehouse:${number}`, kind: 'warehouse', number, label });
    }
    for (const link of orderLinks()) {
      const number = orderNumber(link);
      if (!number) continue;
      const date = found(DATE, words(document.getElementById(`orderDate_${number}`)));
      const total = found(AMOUNT, words(document.getElementById(`totalPrice_${number}`)));
      const label = [`Online Order ${number}`, date, total].filter(Boolean).join(', ');
      purchases.push({ key: `online:${number}`, kind: 'online', number, label });
    }
    const once = purchases.filter((purchase, index) => purchases.findIndex((other) => other.key === purchase.key) === index);
    if (once.length === 0) {
      return {
        ok: false,
        message:
          'There is no list of purchases on this page. On costco.com, open Orders and Purchases and select Warehouse or Online.',
      };
    }
    return { ok: true, purchases: once };
  }

  /** Whether a purchase is in the displayed list, and whether one is displayed. */
  function state({ kind, number }) {
    if (!onCostco) {
      return { listed: false, shown: false };
    }
    if (kind === 'warehouse') {
      return { listed: Boolean(receiptButton(number)), shown: Boolean(receipt()?.querySelector('table tr')) };
    }
    const displayed = words(document.querySelector('[automation-id="orderNumber"]')).split(' ');
    return {
      listed: Boolean(orderLink(number)),
      shown: displayed.includes(number) && Boolean(document.querySelector('[automation-id="itemNumber"]')),
    };
  }

  /** Opens a listed purchase as a person does. */
  function open({ kind, number }) {
    if (!onCostco) return;
    (kind === 'warehouse' ? receiptButton(number) : orderLink(number))?.click();
  }

  /** Goes back to the list: closes the receipt, or leaves the order's page. */
  function close({ kind, number }) {
    if (!onCostco) return;
    if (kind === 'warehouse') {
      const dialog = receipt()?.closest('[role="dialog"]');
      dialog?.querySelector('[automation-id="closePopup"], button[aria-label="Close"]')?.click();
    } else if (!orderLink(number)) {
      history.back();
    }
  }

  globalThis.corgSeveral = { list, state, open, close };
})();
