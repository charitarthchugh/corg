// Captures the Costco receipt or order that the page displays. The
// extension runs this in the tab a person pressed its button on, and the
// value of the last line is what it gets back.
//
// It reads the page as displayed and nothing else: it sends nothing, calls
// nothing of Costco's, and never touches where the site keeps a login. The
// capture is built from a copy of the receipt or order alone, and that copy
// keeps only text and table structure.
(() => {
  const NOT_FOUND =
    'There is no receipt or order to save on this page. On costco.com, open Orders and Purchases, then open a receipt with View Receipt or an order with View Order Details.';

  // Elements that are not what a person reads: code, fields, pictures and
  // anything that loads something.
  const LEFT_OUT = [
    'script', 'style', 'noscript', 'template', 'iframe', 'frame', 'object', 'embed',
    'link', 'meta', 'base', 'input', 'select', 'textarea', 'button', 'img', 'picture',
    'source', 'svg', 'canvas', 'video', 'audio',
  ].join(',');

  // The only attributes a capture keeps: the shape of a table.
  const KEPT_ATTRIBUTES = ['colspan', 'rowspan'];

  const host = location.hostname.toLowerCase();
  if (host !== 'costco.com' && !host.endsWith('.costco.com')) {
    return { ok: false, message: 'This is not a page on costco.com, so there is nothing to save.' };
  }

  /** Strips a copy down to its text and table structure. */
  function clean(copy) {
    for (const element of copy.querySelectorAll(LEFT_OUT)) {
      element.remove();
    }
    const comments = document.createTreeWalker(copy, NodeFilter.SHOW_COMMENT);
    const found = [];
    while (comments.nextNode()) {
      found.push(comments.currentNode);
    }
    for (const comment of found) {
      comment.remove();
    }
    for (const element of [copy, ...copy.querySelectorAll('*')]) {
      for (const name of element.getAttributeNames()) {
        if (!KEPT_ATTRIBUTES.includes(name)) {
          element.removeAttribute(name);
        }
      }
    }
    return copy;
  }

  // The kind is named as Corg names the kind of a purchase: 'warehouse' for
  // a warehouse receipt, of a purchase or of a return, and 'online' for an
  // online order.
  function captured(kind, copy) {
    const title = kind === 'warehouse' ? 'Costco warehouse receipt' : 'Costco online order';
    return {
      ok: true,
      kind,
      html: `<!doctype html><html><head><meta charset="utf-8"><title>${title}, saved by the Corg extension</title></head><body>${copy.outerHTML}</body></html>`,
    };
  }

  // A warehouse receipt, of a purchase or of a return, is open in a dialog
  // over the list of purchases.
  const receipt = document.querySelector('#dataToPrint');
  if (receipt && receipt.querySelector('table tr')) {
    const copy = clean(receipt.cloneNode(true));
    // Corg finds the receipt by this name.
    copy.setAttribute('id', 'dataToPrint');
    return captured('warehouse', copy);
  }

  // An online order is the page from its order number on.
  const orderNumber = document.querySelector('[automation-id="orderNumber"]');
  const items = [...document.querySelectorAll('[automation-id="itemNumber"]')];
  if (orderNumber && items.length > 0) {
    let order = orderNumber.parentElement;
    while (order && !items.every((item) => order.contains(item))) {
      order = order.parentElement;
    }
    if (!order || order === document.documentElement) {
      return { ok: false, message: NOT_FOUND };
    }
    // Where the order number is inside the order, to find it in the copy.
    const way = [];
    for (let at = orderNumber; at !== order; at = at.parentElement) {
      way.unshift([...at.parentElement.children].indexOf(at));
    }
    const copy = order.cloneNode(true);
    // Everything before the order number is the site, not the order: the
    // greeting, the menus, the way back.
    let at = copy;
    for (const index of way) {
      at = at.children[index];
      while (at.previousSibling) {
        at.previousSibling.remove();
      }
    }
    // Costco marks the address, the contact details, the payment method
    // and the membership number as private. Corg does not need them.
    for (const element of copy.querySelectorAll('[data-private]')) {
      element.remove();
    }
    for (const element of copy.querySelectorAll('nav, header, footer, [role="dialog"]')) {
      element.remove();
    }
    return captured('online', clean(copy));
  }

  return { ok: false, message: NOT_FOUND };
})();
