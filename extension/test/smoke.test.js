// A smoke test of the extension: it captures the sample pages the way the
// extension does in a browser, checks that no credential gets into a
// capture, and saves the captures to a real Corg started for the test.
// Nothing here contacts costco.com: the pages are the saved samples.

import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, readdir, rm } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { JSDOM } from 'jsdom';

import { checkConnection, normalizeAddress, save } from '../corg.js';
import { showSeveral } from '../several.js';

const extension = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const repository = path.dirname(extension);
const samples = path.join(repository, 'tests', 'samples', 'costco');
const captureScript = await readFile(path.join(extension, 'capture.js'), 'utf8');

// Made-up credentials of the kinds a signed-in Costco page carries.
const SECRETS = {
  cookie: 'c0stc0-session-cookie-7f3a9b',
  localToken:
    'eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJtYWRlLXVwLW1lbWJlciJ9.bG9jYWwtc3RvcmFnZS1zaWduYXR1cmU',
  sessionToken: 'session-storage-refresh-token-5521',
  script: 'script-embedded-bearer-token-8842',
  scriptInside: 'script-inside-the-receipt-token-1193',
  hiddenField: 'csrf-hidden-field-value-6610',
  meta: 'meta-tag-auth-token-3307',
  attribute: 'data-attribute-id-token-9954',
  comment: 'comment-with-client-secret-2748',
  link: 'access-token-in-a-link-4416',
};

/** Opens a sample as the signed-in page it was saved from, credentials and all. */
async function open(name, { url = 'https://www.costco.com/myaccount/' } = {}) {
  const html = await readFile(path.join(samples, name), 'utf8');
  // Scripts in the page are not run and nothing is fetched: jsdom does
  // neither unless asked to.
  const dom = new JSDOM(html, { url, runScripts: 'outside-only' });
  const { window } = dom;
  const { document } = window;

  document.cookie = `costco_session=${SECRETS.cookie}`;
  window.localStorage.setItem('idToken', SECRETS.localToken);
  window.sessionStorage.setItem('refreshToken', SECRETS.sessionToken);
  const headScript = document.createElement('script');
  headScript.textContent = `window.__AUTH__ = { token: "${SECRETS.script}" };`;
  document.head.append(headScript);
  const meta = document.createElement('meta');
  meta.name = 'authToken';
  meta.content = SECRETS.meta;
  document.head.append(meta);

  // And some inside the receipt or the order itself.
  const inside =
    document.querySelector('#dataToPrint table') ??
    document.querySelector('[automation-id="itemNumber"]') ??
    document.body;
  inside.setAttribute('data-id-token', SECRETS.attribute);
  inside.setAttribute('onclick', `send("${SECRETS.attribute}")`);
  const script = document.createElement('script');
  script.textContent = `var token = "${SECRETS.scriptInside}";`;
  const field = document.createElement('input');
  field.type = 'hidden';
  field.name = 'csrfToken';
  field.setAttribute('value', SECRETS.hiddenField);
  const link = document.createElement('a');
  link.href = `https://www.costco.com/OrderStatusCmd?access_token=${SECRETS.link}`;
  link.textContent = 'Track';
  inside.parentNode.append(script, field, link, document.createComment(SECRETS.comment));

  // What the page keeps credentials in must never even be read.
  const read = [];
  const watch = (object, name) =>
    Object.defineProperty(object, name, {
      configurable: true,
      get() {
        read.push(name);
        return '';
      },
    });
  watch(document, 'cookie');
  watch(window, 'localStorage');
  watch(window, 'sessionStorage');
  return { window, read };
}

/** Runs the capture script in a page, as the extension injects it. */
function capture(page) {
  return page.window.eval(captureScript);
}

function assertNoCredentials(captured, page, name) {
  for (const [kind, secret] of Object.entries(SECRETS)) {
    assert.ok(!captured.html.includes(secret), `${name}: the ${kind} credential was captured`);
  }
  assert.doesNotMatch(captured.html, /<script|<input|<iframe|javascript:|\son\w+=/i, name);
  assert.doesNotMatch(captured.html, /eyJ[\w-]{8,}\.[\w-]{8,}/, name);
  assert.deepEqual(page.read, [], `${name}: the capture read ${page.read}`);
}

const expected = async (name) => JSON.parse(await readFile(path.join(samples, `${name}.json`), 'utf8'));

describe('capturing the displayed page', () => {
  test('a warehouse receipt is captured without the rest of the page', async () => {
    const page = await open('warehouse_receipt.html');
    const captured = capture(page);

    assert.equal(captured.ok, true);
    assert.equal(captured.kind, 'warehouse');
    assert.match(captured.html, /21099920100422611071815/);
    for (const line of (await expected('warehouse_receipt')).lines) {
      assert.ok(captured.html.includes(line.item_number), line.item_number);
    }
    // The greeting, the list of other purchases and the site's links are
    // not the receipt.
    assert.doesNotMatch(captured.html, /Hello, Alex|\$54\.10|Kirkland Signature|Find a Warehouse/);
    assertNoCredentials(captured, page, 'warehouse_receipt.html');
  });

  test('an online order is captured without the rest of the page', async () => {
    const page = await open('online_order_in_progress.html');
    const captured = capture(page);

    assert.equal(captured.ok, true);
    assert.equal(captured.kind, 'online');
    assert.match(captured.html, /Order Number 1000000003/);
    for (const line of (await expected('online_order_in_progress')).lines) {
      assert.ok(captured.html.includes(`Item ${line.item_number}`), line.item_number);
    }
    assert.doesNotMatch(captured.html, /Hello, Alex|Find a Warehouse|Account Home/);
    // Nor are the address, the contact details and the payment method needed.
    assert.doesNotMatch(captured.html, /EXAMPLE WAY|alex@example\.com|555-0100|Ending in/);
    assertNoCredentials(captured, page, 'online_order_in_progress.html');
  });

  test('no sample page gives up a credential', async () => {
    const pages = (await readdir(samples)).filter((name) => name.endsWith('.html'));
    assert.ok(pages.length >= 8);
    for (const name of pages) {
      const page = await open(name);
      const captured = capture(page);
      if (captured.ok) {
        assertNoCredentials(captured, page, name);
      } else {
        assert.equal(captured.html, undefined, name);
        assert.deepEqual(page.read, [], name);
      }
    }
  });

  test('a list of purchases or orders is not captured: it says to open one', async () => {
    for (const name of ['warehouse_purchase_list.html', 'online_order_list.html']) {
      const captured = capture(await open(name));
      assert.equal(captured.ok, false, name);
      assert.match(captured.message, /View Receipt/, name);
      assert.match(captured.message, /View Order Details/, name);
    }
  });

  test('a page that is not on costco.com is not captured', async () => {
    const page = await open('warehouse_receipt.html', { url: 'https://costco.com.example.net/receipt' });
    const captured = capture(page);
    assert.equal(captured.ok, false);
    assert.match(captured.message, /costco\.com/);
    assert.equal(captured.html, undefined);
  });
});

describe('what the extension is allowed to do', () => {
  test('it asks for the fewest permissions', async () => {
    const manifest = JSON.parse(await readFile(path.join(extension, 'manifest.json'), 'utf8'));
    assert.equal(manifest.manifest_version, 3);
    // activeTab: the tab a person presses the button on, and only then.
    // scripting: to run the capture in it. storage: to keep the connection.
    assert.deepEqual([...manifest.permissions].sort(), ['activeTab', 'scripting', 'storage']);
    // No page is reachable until a person connects an installation, and
    // then only that installation: never costco.com.
    assert.equal(manifest.host_permissions, undefined);
    assert.equal(manifest.content_scripts, undefined);
    assert.equal(manifest.background, undefined);
    assert.deepEqual(manifest.optional_host_permissions, ['http://*/*', 'https://*/*']);
  });

  test('nothing in it calls Costco or reads where a login is kept', async () => {
    const sources = (await readdir(extension)).filter((name) => /\.(js|html)$/.test(name));
    assert.ok(sources.includes('capture.js') && sources.includes('popup.js'));
    for (const name of sources) {
      const source = await readFile(path.join(extension, name), 'utf8');
      assert.doesNotMatch(source, /graphql|ecom-api|XMLHttpRequest|WebSocket|sendBeacon/i, name);
      assert.doesNotMatch(source, /\.cookie|chrome\.cookies|localStorage|sessionStorage|indexedDB|webRequest/, name);
      if (name !== 'corg.js') {
        assert.doesNotMatch(source, /\bfetch\(/, `${name} sends something itself`);
      }
    }
  });

  test('an address is reduced to where the installation is', () => {
    assert.equal(normalizeAddress(' http://localhost:3000/extension '), 'http://localhost:3000');
    assert.equal(normalizeAddress('corg.example.net'), 'https://corg.example.net');
    assert.throws(() => normalizeAddress(''), /address/);
    assert.throws(() => normalizeAddress('ftp://corg.example.net'), /http/);
  });
});

const realFetch = globalThis.fetch;

/**
 * Starts a real Corg on a temporary folder, with an Owner, a membership and
 * a connection for the extension.
 */
async function startCorg() {
  const corgBinary = process.env.CORG_BIN ?? path.join(repository, 'target', 'debug', 'corg');
  assert.ok(existsSync(corgBinary), `${corgBinary} is missing: run "cargo build" first, or scripts/test-extension.sh`);
  const folder = await mkdtemp(path.join(tmpdir(), 'corg-extension-test-'));
  const port = await new Promise((resolve) => {
    const probe = createServer().listen(0, '127.0.0.1', () => {
      const { port } = probe.address();
      probe.close(() => resolve(port));
    });
  });
  const address = `http://127.0.0.1:${port}`;
  const server = spawn(corgBinary, [], {
    cwd: folder,
    env: {
      PATH: process.env.PATH,
      CORG_DATABASE_URL: `sqlite://${folder}/corg.db?mode=rwc`,
      CORG_DATA_DIR: path.join(folder, 'data'),
      CORG_LISTEN: `127.0.0.1:${port}`,
    },
    stdio: 'ignore',
  });
  const stop = async () => {
    server.kill();
    await rm(folder, { recursive: true, force: true });
  };
  let cookie;
  const api = async (method, route, body) => {
    const response = await realFetch(address + route, {
      method,
      headers: { 'content-type': 'application/json', ...(cookie ? { cookie } : {}) },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    assert.ok(response.ok, `${method} ${route}: ${response.status}`);
    return response;
  };
  try {
    for (let tries = 0; ; tries += 1) {
      try {
        await realFetch(`${address}/api/setup`);
        break;
      } catch (error) {
        assert.ok(tries < 200 && server.exitCode === null, `Corg did not start: ${error}`);
        await new Promise((resolve) => setTimeout(resolve, 50));
      }
    }
    const setUp = await api('POST', '/api/setup', { name: 'Robin', password: 'correct horse battery' });
    cookie = setUp.headers.getSetCookie()[0].split(';')[0];
    await api('POST', '/api/memberships', { name: 'Gold Star' });
    const made = await (await api('POST', '/api/extension-connections', { name: 'Smoke test' })).json();
    return { address, api, stop, connectionId: made.id, connection: { address, code: made.code } };
  } catch (error) {
    await stop();
    throw error;
  }
}

describe('saving captures to Corg', () => {
  let corg;
  let address;
  let api;
  let connection;
  let connectionId;
  let memberships;
  const contacted = [];

  before(async () => {
    corg = await startCorg();
    ({ address, api, connection, connectionId } = corg);

    // From here on, everything the extension's own code sends is watched.
    globalThis.fetch = (resource, options) => {
      contacted.push(String(resource));
      return realFetch(resource, options);
    };
    const checked = await checkConnection(connection);
    assert.equal(checked.ok, true);
    assert.equal(checked.person, 'Robin');
    memberships = checked.memberships;
    assert.deepEqual(memberships.map((membership) => membership.name), ['Gold Star']);
  });

  after(async () => {
    globalThis.fetch = realFetch;
    await corg?.stop();
  });

  const saveSample = async (name) => {
    const captured = capture(await open(name));
    assert.equal(captured.ok, true, name);
    return save(connection, captured, memberships[0].id);
  };
  const record = async (link) => {
    assert.ok(link.startsWith(`${address}/`), link);
    const route = new URL(link).pathname;
    return (await api('GET', `/api${route}`)).json();
  };

  test('a displayed warehouse receipt is saved, with a link to the purchase', async () => {
    const saved = await saveSample('warehouse_receipt.html');
    assert.equal(saved.status, 'saved', saved.message);
    assert.match(saved.message, /Warehouse Purchase/);
    const purchase = await record(saved.link);
    const sample = await expected('warehouse_receipt');
    assert.equal(purchase.receipt_number, sample.receipt_number);
    assert.equal(purchase.total_cents, sample.total_cents);
    assert.equal(purchase.lines.length, sample.lines.length);
    assert.equal(purchase.needs_review, false);
    assert.equal(purchase.added_by, 'Robin');
  });

  test('saving the same receipt again changes nothing and says so', async () => {
    const saved = await saveSample('warehouse_receipt.html');
    assert.equal(saved.status, 'saved');
    assert.match(saved.message, /already/i);
    assert.equal((await (await api('GET', '/api/purchases')).json()).filter((p) => p.kind === 'warehouse').length, 1);
  });

  test('a displayed Online Order is saved with its progress', async () => {
    const saved = await saveSample('online_order_in_progress.html');
    assert.equal(saved.status, 'saved', saved.message);
    assert.match(saved.message, /Online Order/);
    const purchase = await record(saved.link);
    const sample = await expected('online_order_in_progress');
    assert.equal(purchase.order_number, sample.order_number);
    assert.equal(purchase.total_cents, sample.total_cents);
    assert.equal(purchase.lines.length, sample.lines.length);
    assert.equal(purchase.needs_review, false);
  });

  test('a displayed return receipt is saved as a return', async () => {
    const saved = await saveSample('warehouse_return_receipt.html');
    assert.equal(saved.status, 'saved', saved.message);
    assert.match(saved.message, /return/);
    assert.match(saved.link, /\/returns\/\d+$/);
    const sample = await expected('warehouse_return_receipt');
    const returned = await record(saved.link);
    assert.equal(returned.receipt_number, sample.receipt_number);
    assert.equal(returned.refund_total_cents, sample.total_cents);
  });

  test('a receipt that does not add up is saved as Needs Review', async () => {
    const saved = await saveSample('warehouse_receipt_wrong_total.html');
    assert.equal(saved.status, 'needs_review', saved.message);
    assert.match(saved.message, /Needs Review/);
    assert.equal((await record(saved.link)).needs_review, true);
  });

  test('a save that Corg cannot read fails with its reason', async () => {
    const captured = { ok: true, kind: 'warehouse', html: '<!doctype html><html><body><div id="dataToPrint">Nothing</div></body></html>' };
    const saved = await save(connection, captured, memberships[0].id);
    assert.equal(saved.status, 'failed');
    assert.match(saved.message, /did not find a warehouse receipt/);
    assert.equal(saved.link, `${address}/purchases/new`);
  });

  test('what is in Trash is not saved again: it says to restore it', async () => {
    const saved = await saveSample('warehouse_receipt_discounts.html');
    assert.equal(saved.status, 'saved', saved.message);
    await api('DELETE', `/api${new URL(saved.link).pathname}`);

    const again = await saveSample('warehouse_receipt_discounts.html');
    assert.equal(again.status, 'failed');
    assert.match(again.message, /Trash/);
    assert.equal(again.link, `${address}/trash`);
  });

  test('once access is revoked in Corg, saving fails and says why', async () => {
    await api('DELETE', `/api/extension-connections/${connectionId}`);
    const saved = await saveSample('warehouse_receipt_discounts.html');
    assert.equal(saved.status, 'failed');
    assert.match(saved.message, /revoked/);
    assert.equal((await checkConnection(connection)).ok, false);
  });

  test('an installation that cannot be reached is a failure, not an exception', async () => {
    const saved = await save({ address: 'http://127.0.0.1:9', code: connection.code }, { ok: true, kind: 'warehouse', html: '<html></html>' }, 1);
    assert.equal(saved.status, 'failed');
    assert.match(saved.message, /reach/);
  });

  test('the extension contacted only the installation', () => {
    assert.ok(contacted.length >= 8);
    for (const url of contacted) {
      assert.ok(url.startsWith(`${address}/api/`) || url.startsWith('http://127.0.0.1:9/api/'), url);
    }
  });
});


describe('saving several purchases at once', () => {
  const RECEIPTS = ['21099920100422611071815', '21099920200172610240905', '21099920100082610031430'];
  let corg;
  let address;
  const contacted = [];
  // What the browser would keep for the extension, and the tabs it may read.
  const kept = {};
  const tabs = new Map();
  let events = [];

  before(async () => {
    corg = await startCorg();
    address = corg.address;
    globalThis.fetch = (resource, options) => {
      contacted.push(String(resource));
      return realFetch(resource, options);
    };
    Object.assign(kept, { accepted: true, connection: corg.connection });
    globalThis.chrome = {
      storage: {
        local: {
          get: async (keys) =>
            Object.fromEntries(keys.filter((key) => key in kept).map((key) => [key, structuredClone(kept[key])])),
          set: async (values) => void Object.assign(kept, structuredClone(values)),
        },
      },
      scripting: {
        // Runs a file of the extension, or a function, in a tab: as the
        // browser does, and only while the tab is there.
        executeScript: async ({ target, files, func, args = [] }) => {
          const page = tabs.get(target.tabId);
          if (!page) throw new Error(`No tab with id ${target.tabId}`);
          if (func) return [{ result: page.window.eval(`(${func})`)(...args) }];
          let result;
          for (const name of files) {
            result = page.window.eval(await readFile(path.join(extension, name), 'utf8'));
          }
          return [{ result }];
        },
      },
    };
  });

  after(async () => {
    globalThis.fetch = realFetch;
    delete globalThis.chrome;
    await corg?.stop();
  });

  const inTab = (page) => {
    const id = tabs.size + 1;
    tabs.set(id, page);
    return id;
  };

  /** The receipt dialog of a sample, as Costco adds it over the list. */
  async function receiptDialog(name) {
    const sample = new JSDOM(await readFile(path.join(samples, name), 'utf8'));
    return sample.window.document.querySelector('#dataToPrint').closest('[role="dialog"]').parentElement.outerHTML;
  }

  /**
   * The Warehouse tab as a signed-in page. Pressing View Receipt shows the
   * next sample named for that purchase, or nothing when none is left.
   */
  async function warehouseList(shows = {}) {
    const page = await open('warehouse_purchase_list.html');
    const { document } = page.window;
    page.opened = [];
    for (const [number, names] of Object.entries(shows)) {
      const dialogs = await Promise.all(names.map((name) => name && receiptDialog(name)));
      const button = document.querySelector(`button[aria-describedby="viewRecieptBtn_${number}"]`);
      button.addEventListener('click', () => {
        assert.equal(document.querySelector('#dataToPrint'), null, 'two receipts were open at once');
        page.opened.push(number);
        events.push(`open ${number}`);
        const dialog = dialogs.shift();
        if (!dialog) return;
        document.body.insertAdjacentHTML('beforeend', dialog);
        const shown = document.body.lastElementChild;
        // Costco closes it from the cross in its corner and from Close below it.
        for (const close of shown.querySelectorAll('button[aria-label="Close"], [automation-id="closePopup"]')) {
          close.addEventListener('click', () => shown.remove());
        }
      });
    }
    return page;
  }

  /** The Online tab. Following View Order Details shows the sample named for that order. */
  async function onlineList(shows = {}) {
    const page = await open('online_order_list.html');
    const { window } = page;
    page.opened = [];
    const list = window.document.body.innerHTML;
    const details = {};
    for (const [number, name] of Object.entries(shows)) {
      const sample = new JSDOM(await readFile(path.join(samples, name), 'utf8'));
      details[number] = sample.window.document.body.innerHTML;
    }
    window.addEventListener('hashchange', () => {
      const number = /orderdetails\/(\d+)/.exec(window.location.hash)?.[1];
      if (number) {
        page.opened.push(number);
        events.push(`open ${number}`);
      }
      window.document.body.innerHTML = number ? (details[number] ?? '<p>Loading</p>') : list;
    });
    return page;
  }

  // The clock is replaced: a wait is noted and is over at once.
  const noWait = async (ms) => {
    events.push(`wait ${ms}`);
    await new Promise((resolve) => setImmediate(resolve));
  };

  /** Opens the extension's window for saving several purchases from a tab. */
  async function several(tabId, sleep = noWait) {
    const dom = new JSDOM(await readFile(path.join(extension, 'several.html'), 'utf8'));
    await showSeveral(dom.window.document, tabId, { sleep });
    return dom.window.document;
  }
  const rows = (document) => [...document.querySelectorAll('#purchases li')];
  const set = (box, checked) => {
    box.checked = checked;
    box.dispatchEvent(new box.ownerDocument.defaultView.Event('change', { bubbles: true }));
  };
  const choose = (document, wanted) =>
    rows(document).forEach((row, index) => set(row.querySelector('input'), wanted.includes(index)));
  const accept = (document) => set(document.getElementById('accept'), true);
  const start = (document) => document.getElementById('start');
  const finished = async (document) => {
    for (let tries = 0; !document.getElementById('stop').hidden; tries += 1) {
      assert.ok(tries < 2000, 'the save did not end');
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
  };
  const statuses = (document) => rows(document).map((row) => row.dataset.status);
  const record = async (row) => {
    const link = row.querySelector('a').href;
    assert.ok(link.startsWith(`${address}/`), link);
    return (await corg.api('GET', `/api${new URL(link).pathname}`)).json();
  };
  const warehousePurchases = async () =>
    (await (await corg.api('GET', '/api/purchases')).json()).filter((purchase) => purchase.kind === 'warehouse');

  test('the listed purchases can be chosen, and none is opened before the stronger warning is accepted', async () => {
    const page = await warehouseList(Object.fromEntries(RECEIPTS.map((number) => [number, []])));
    const document = await several(inTab(page));

    assert.equal(rows(document).length, 3);
    assert.match(rows(document)[0].textContent, /11\/07\/2026/);
    assert.match(rows(document)[0].textContent, /\$70\.09/);
    assert.match(rows(document)[2].textContent, /10\/03\/2026/);

    const warning = document.getElementById('warning').textContent;
    assert.match(warning, /terms of use/);
    assert.match(warning, /riskier than saving one/);
    assert.match(warning, /your Costco account/);

    choose(document, [0, 2]);
    assert.equal(start(document).disabled, true);
    start(document).click();
    accept(document);
    assert.equal(start(document).disabled, false);
    choose(document, []);
    assert.equal(start(document).disabled, true);

    await new Promise((resolve) => setTimeout(resolve, 20));
    assert.deepEqual(page.opened, []);
    assert.deepEqual(page.read, []);
  });

  test('the chosen purchases are opened one at a time with a pause, and each shows how it went', async () => {
    events = [];
    const page = await warehouseList({
      [RECEIPTS[0]]: ['warehouse_receipt.html'],
      [RECEIPTS[1]]: ['warehouse_receipt_wrong_total.html'],
      [RECEIPTS[2]]: ['warehouse_receipt_discounts.html'],
    });
    const document = await several(inTab(page));
    choose(document, [0, 1]);
    accept(document);
    start(document).click();
    await finished(document);

    assert.deepEqual(statuses(document), ['saved', 'needs_review', undefined]);
    assert.match(rows(document)[0].textContent, /Saved/);
    assert.match(rows(document)[1].textContent, /Needs Review/);
    assert.equal((await record(rows(document)[0])).receipt_number, (await expected('warehouse_receipt')).receipt_number);
    assert.equal((await record(rows(document)[1])).needs_review, true);

    // Only the chosen ones were opened, and not straight after one another.
    assert.deepEqual(page.opened, RECEIPTS.slice(0, 2));
    const between = events.slice(events.indexOf(`open ${RECEIPTS[0]}`), events.indexOf(`open ${RECEIPTS[1]}`));
    const waited = between.filter((event) => event.startsWith('wait ')).map((event) => Number(event.slice(5)));
    assert.ok(Math.max(...waited) >= 3000, `the pause was ${waited}`);
    // The list is as it was, with no receipt left open.
    assert.equal(page.window.document.querySelector('#dataToPrint'), null);

    // The warning was accepted for that save only.
    assert.equal(document.getElementById('accept').checked, false);
    assert.equal(start(document).disabled, true);
    assert.deepEqual(page.read, []);
    assert.equal((await warehousePurchases()).length, 2);
  });

  test('a purchase that Costco does not show fails, and can be retried', async () => {
    const page = await warehouseList({ [RECEIPTS[2]]: [null, 'warehouse_receipt_discounts.html'] });
    const document = await several(inTab(page));

    // What this browser saved before is not chosen again.
    assert.deepEqual(rows(document).map((row) => row.querySelector('input').checked), [false, false, true]);
    assert.match(rows(document)[0].textContent, /Saved before/);

    accept(document);
    start(document).click();
    await finished(document);
    assert.deepEqual(statuses(document), ['known', 'known', 'failed']);
    assert.match(rows(document)[2].textContent, /Failed/);
    assert.match(rows(document)[2].textContent, /did not show/);
    assert.equal((await warehousePurchases()).length, 2);

    // It is still chosen, and retrying needs the warning accepted again.
    assert.equal(rows(document)[2].querySelector('input').checked, true);
    assert.equal(start(document).disabled, true);
    accept(document);
    start(document).click();
    await finished(document);
    assert.equal(statuses(document)[2], 'saved');
    assert.deepEqual(page.opened, [RECEIPTS[2], RECEIPTS[2]]);
    assert.equal((await warehousePurchases()).length, 3);
  });

  test('purchases saved before are not duplicated', async () => {
    const page = await warehouseList({
      [RECEIPTS[0]]: ['warehouse_receipt.html'],
      [RECEIPTS[1]]: ['warehouse_receipt_wrong_total.html'],
      [RECEIPTS[2]]: ['warehouse_receipt_discounts.html'],
    });
    const document = await several(inTab(page));
    choose(document, [0, 1, 2]);
    accept(document);
    start(document).click();
    await finished(document);

    assert.deepEqual(statuses(document), ['saved', 'needs_review', 'saved']);
    assert.match(rows(document)[0].textContent, /already had/);
    assert.equal((await warehousePurchases()).length, 3);
  });

  test('the save can be stopped, and what was saved already is kept', async () => {
    const page = await warehouseList({
      [RECEIPTS[0]]: ['warehouse_receipt.html'],
      [RECEIPTS[1]]: ['warehouse_receipt_wrong_total.html'],
      [RECEIPTS[2]]: ['warehouse_receipt_discounts.html'],
    });
    let document;
    // The person presses Stop during the pause after the first purchase.
    const stopInThePause = (ms) => {
      if (ms < 3000) return noWait(ms);
      document.getElementById('stop').click();
      return new Promise(() => {});
    };
    document = await several(inTab(page), stopInThePause);
    choose(document, [0, 1, 2]);
    accept(document);
    start(document).click();
    assert.equal(document.getElementById('stop').hidden, false);
    await finished(document);

    assert.deepEqual(page.opened, [RECEIPTS[0]]);
    assert.deepEqual(statuses(document), ['saved', 'not_saved', 'not_saved']);
    assert.equal((await record(rows(document)[0])).receipt_number, (await expected('warehouse_receipt')).receipt_number);
    assert.equal(page.window.document.querySelector('#dataToPrint'), null);
  });

  test('nothing more is opened once the Costco page is closed', async () => {
    const page = await warehouseList({
      [RECEIPTS[0]]: ['warehouse_receipt.html'],
      [RECEIPTS[1]]: ['warehouse_receipt_wrong_total.html'],
    });
    const tabId = inTab(page);
    const closeInThePause = (ms) => {
      if (ms >= 3000) tabs.set(tabId, undefined);
      return noWait(ms);
    };
    const document = await several(tabId, closeInThePause);
    choose(document, [0, 1, 2]);
    accept(document);
    start(document).click();
    await finished(document);

    assert.deepEqual(page.opened, [RECEIPTS[0]]);
    assert.deepEqual(statuses(document), ['saved', 'failed', 'not_saved']);
    assert.match(document.getElementById('message').textContent, /Costco page/);
  });

  test('Online Orders are opened and saved the same way', async () => {
    const page = await onlineList({ 1000000001: 'online_order_delivered.html' });
    const document = await several(inTab(page));
    assert.equal(rows(document).length, 2);
    assert.match(rows(document)[0].textContent, /1000000002/);
    assert.match(rows(document)[1].textContent, /10\/05\/2026/);
    assert.match(rows(document)[1].textContent, /\$55\.56/);

    accept(document);
    start(document).click();
    await finished(document);

    // Costco showed nothing for the first order, and the second was still reached.
    assert.deepEqual(page.opened, ['1000000002', '1000000001']);
    assert.deepEqual(statuses(document), ['failed', 'saved']);
    const order = await record(rows(document)[1]);
    assert.equal(order.order_number, '1000000001');
    assert.equal(order.total_cents, (await expected('online_order_delivered')).total_cents);
    // The person is back on the list.
    assert.ok(page.window.document.getElementById('orderNumber_1000000001'));
    assert.deepEqual(page.read, []);
  });

  test('a page without a list of purchases says where to find one', async () => {
    const order = await several(inTab(await open('online_order_delivered.html')));
    assert.match(order.getElementById('message').textContent, /Orders and Purchases/);
    assert.equal(order.getElementById('several').hidden, true);

    const elsewhere = await open('warehouse_purchase_list.html', { url: 'https://costco.com.example.net/orders' });
    const document = await several(inTab(elsewhere));
    assert.match(document.getElementById('message').textContent, /costco\.com/);
    assert.equal(rows(document).length, 0);
  });

  test('saving several contacted only the installation', () => {
    assert.ok(contacted.length >= 8);
    for (const url of contacted) {
      assert.ok(url.startsWith(`${address}/api/`), url);
    }
  });
});
