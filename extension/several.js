// Saving several purchases at once: the window that lists the purchases on
// Costco's page, asks for the stronger warning to be accepted, and then
// opens the chosen ones in that page one at a time and saves each as the
// single save does. It only runs while this window and the Costco page are
// both open.

import { checkConnection } from './corg.js';
import { saveDisplayed } from './tab.js';

// How long nothing is opened after a purchase.
const PAUSE_MS = 5000;
// How often, and for how long, the page is looked at for a purchase to
// appear or to go away again.
const LOOK_EVERY_MS = 300;
const PATIENCE_MS = 20000;

const STATUS_WORDS = {
  known: 'Saved before',
  waiting: 'Waiting',
  opening: 'Opening',
  saved: 'Saved',
  needs_review: 'Needs Review',
  failed: 'Failed',
  not_saved: 'Not saved',
};

const PAGE_GONE =
  "The extension cannot read the Costco page now, so it opened no more purchases. Open Orders and Purchases on costco.com and press the extension's button. Then select to save several purchases again.";
const LIST_GONE =
  'The Costco page did not show the list again, so the extension opened no more purchases. Open Orders and Purchases again, then read the list again.';

/** Runs one step of several-page.js in the Costco tab. */
async function inTab(tabId, step, purchase) {
  await chrome.scripting.executeScript({ target: { tabId }, files: ['several-page.js'] });
  const [injected] = await chrome.scripting.executeScript({
    target: { tabId },
    func: (name, argument) => globalThis.corgSeveral[name](argument),
    args: [step, purchase ?? null],
  });
  return injected.result;
}

/**
 * Opens one listed purchase in the tab, saves it and goes back to the list.
 * Gives what `save` gives, with `halt` set to a reason when nothing more
 * should be opened.
 */
async function saveOne(tabId, purchase, membershipId, sleep) {
  const until = async (wanted) => {
    for (let waited = 0; ; waited += LOOK_EVERY_MS) {
      if (wanted(await inTab(tabId, 'state', purchase))) return true;
      if (waited >= PATIENCE_MS) return false;
      await sleep(LOOK_EVERY_MS);
    }
  };
  const backToTheList = async () => {
    await inTab(tabId, 'close', purchase);
    return until((page) => page.listed && !page.shown);
  };
  const what = purchase.kind === 'warehouse' ? 'receipt' : 'order';

  let page = await inTab(tabId, 'state', purchase);
  if (page.shown) {
    // Something is open already: start from the list.
    await backToTheList();
    page = await inTab(tabId, 'state', purchase);
  }
  if (!page.listed || page.shown) {
    return { status: 'failed', message: 'It is not in the list on the Costco page now. Read the list again.' };
  }

  await inTab(tabId, 'open', purchase);
  const result = (await until((now) => now.shown))
    ? await saveDisplayed(tabId, membershipId)
    : { status: 'failed', message: `Costco did not show this ${what}. Try it again, or open it yourself and save that page.` };
  if (!(await backToTheList())) {
    return { ...result, halt: LIST_GONE };
  }
  return result;
}

const realSleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/**
 * Shows the window in `document` (several.html) for the Costco tab
 * `tabId`. `sleep` is how it waits.
 */
export async function showSeveral(document, tabId, { sleep = realSleep } = {}) {
  const element = (id) => document.getElementById(id);
  let rows = [];
  let known = {};
  let running = false;
  let stop = () => {};

  function say(message) {
    element('message').textContent = message ?? '';
    element('message').hidden = !message;
  }

  function mark(row, status, message, link) {
    row.status = status;
    if (status) {
      row.item.dataset.status = status;
    } else {
      delete row.item.dataset.status;
    }
    row.how.textContent = status ? `${STATUS_WORDS[status]}${message ? ': ' : ''}` : '';
    row.note.textContent = message ? `${message} ` : ' ';
    row.link.hidden = !link;
    if (link) {
      row.link.href = link;
      row.link.textContent = status === 'failed' ? 'Enter it by hand' : 'Open it in Corg';
    }
  }

  function refresh() {
    for (const row of rows) {
      row.box.disabled = running;
    }
    element('membership').disabled = running;
    element('accept').disabled = running;
    element('reread').disabled = running;
    element('stop').hidden = !running;
    element('start').disabled = running || !element('accept').checked || !rows.some((row) => row.box.checked);
  }

  function listRows(purchases) {
    rows = purchases.map((purchase) => {
      const item = document.createElement('li');
      const choice = document.createElement('label');
      choice.className = 'choice';
      const box = document.createElement('input');
      box.type = 'checkbox';
      box.addEventListener('change', refresh);
      choice.append(box, purchase.label);
      const how = document.createElement('span');
      how.className = 'status';
      const note = document.createElement('span');
      const link = document.createElement('a');
      link.target = '_blank';
      link.rel = 'noreferrer';
      item.append(choice, how, note, link);
      const row = { purchase, item, box, how, note, link };
      // What this browser saved before is listed, but not chosen again.
      const before = known[purchase.key];
      box.checked = !before;
      mark(row, before ? 'known' : undefined, undefined, before);
      return row;
    });
    element('purchases').replaceChildren(...rows.map((row) => row.item));
  }

  async function read() {
    say();
    element('several').hidden = true;
    rows = [];
    element('purchases').replaceChildren();
    const { accepted, connection, membershipId, severalSaved = {} } = await chrome.storage.local.get([
      'accepted',
      'connection',
      'membershipId',
      'severalSaved',
    ]);
    known = severalSaved;
    if (!accepted || !connection) {
      return say("The extension is not connected to Corg yet. Press its button and follow the steps there first.");
    }
    const checked = await checkConnection(connection);
    if (!checked.ok) {
      return say(checked.message);
    }
    if (checked.memberships.length === 0) {
      return say('Corg has no membership yet. Add one in Corg, in Memberships. Then open this again.');
    }
    element('membership').replaceChildren(
      ...checked.memberships.map((membership) => {
        const option = document.createElement('option');
        option.value = String(membership.id);
        option.textContent = membership.name;
        option.selected = membership.id === membershipId;
        return option;
      }),
    );
    element('membership-choice').hidden = checked.memberships.length < 2;

    let listed;
    try {
      listed = await inTab(tabId, 'list');
    } catch {
      listed = { ok: false, message: PAGE_GONE };
    }
    if (!listed.ok) {
      return say(listed.message);
    }
    listRows(listed.purchases);
    element('several').hidden = false;
    refresh();
  }

  async function saveChosen() {
    const chosen = rows.filter((row) => row.box.checked);
    if (running || !element('accept').checked || chosen.length === 0) {
      return;
    }
    running = true;
    // The warning is accepted for this save only.
    element('accept').checked = false;
    refresh();
    let stopped = false;
    const stopping = new Promise((resolve) => {
      stop = () => {
        stopped = true;
        resolve();
      };
    });
    say();
    const membershipId = Number(element('membership').value);
    await chrome.storage.local.set({ membershipId });
    for (const row of chosen) {
      mark(row, 'waiting');
    }
    refresh();

    let halted;
    for (const [index, row] of chosen.entries()) {
      if (index > 0) {
        element('progress').textContent = 'Pause before the next purchase.';
        await Promise.race([sleep(PAUSE_MS), stopping]);
      }
      if (stopped) break;
      element('progress').textContent = `Save ${index + 1} of ${chosen.length} is in progress.`;
      mark(row, 'opening');
      let result;
      try {
        result = await saveOne(tabId, row.purchase, membershipId, sleep);
      } catch {
        result = { status: 'failed', message: 'The Costco page is closed, or it shows a different page.', halt: PAGE_GONE };
      }
      mark(row, result.status, result.message, result.link);
      if (result.status !== 'failed') {
        row.box.checked = false;
        known = { ...known, [row.purchase.key]: result.link };
        await chrome.storage.local.set({ severalSaved: known });
      }
      if (result.halt) {
        halted = result.halt;
        break;
      }
    }
    for (const row of chosen) {
      if (row.status === 'waiting') {
        mark(row, 'not_saved');
      }
    }

    const count = (status) => chosen.filter((row) => row.status === status).length;
    const failed = count('failed');
    const left = count('not_saved');
    const summary = [`${count('saved')} saved`, `${count('needs_review')} Needs Review`, `${failed} failed`];
    if (left > 0) {
      summary.push(`${left} not saved`);
    }
    element('progress').textContent =
      `${stopped ? 'Stopped' : 'Done'}: ${summary.join(', ')}.` +
      (failed + left > 0 ? ' What failed or was not saved is still chosen: to try it again, accept the warning again and save.' : '');
    say(halted);
    running = false;
    refresh();
  }

  element('accept').addEventListener('change', refresh);
  element('start').addEventListener('click', saveChosen);
  element('stop').addEventListener('click', () => {
    element('progress').textContent = 'The save will stop after the open purchase.';
    stop();
  });
  element('reread').addEventListener('click', read);

  await read();
}
