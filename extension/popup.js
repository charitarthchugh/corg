// The extension's window: the notice, connecting, saving the page in the
// tab it was opened on, and opening the window that saves several.

import { checkConnection, normalizeAddress } from './corg.js';
import { saveDisplayed } from './tab.js';

const STATUS_WORDS = { saved: 'Saved', needs_review: 'Needs Review', failed: 'Failed' };

const element = (id) => document.getElementById(id);
const stored = (keys) => chrome.storage.local.get(keys);

function say(message) {
  element('message').textContent = message ?? '';
  element('message').hidden = !message;
}

function show(section) {
  for (const id of ['notice', 'connect', 'main']) {
    element(id).hidden = id !== section;
  }
}

function listSaves(saves) {
  element('no-saves').hidden = saves.length > 0;
  element('saves').replaceChildren(
    ...saves.map((saved) => {
      const item = document.createElement('li');
      const status = document.createElement('span');
      status.className = 'status';
      status.textContent = `${STATUS_WORDS[saved.status]}: `;
      const when = document.createElement('time');
      when.textContent = new Date(saved.at).toLocaleString();
      item.append(status, saved.message, ' ');
      if (saved.link) {
        const link = document.createElement('a');
        link.href = saved.link;
        link.target = '_blank';
        link.rel = 'noreferrer';
        link.textContent = saved.status === 'failed' ? 'Enter it by hand' : 'Open it in Corg';
        item.append(link, ' ');
      }
      item.append(when);
      return item;
    }),
  );
}

async function render() {
  const { accepted, connection, saves = [], membershipId } = await stored([
    'accepted',
    'connection',
    'saves',
    'membershipId',
  ]);
  if (!accepted) {
    return show('notice');
  }
  if (!connection) {
    return show('connect');
  }
  show('main');
  listSaves(saves);
  element('connected-to').textContent = `Connected to ${connection.address}.`;
  element('save').disabled = true;
  element('several').disabled = true;

  const checked = await checkConnection(connection);
  if (!checked.ok) {
    say(checked.message);
    if (checked.revoked) {
      await chrome.storage.local.remove('connection');
      show('connect');
    }
    return;
  }
  const household = checked.householdName || 'Corg';
  element('connected-to').textContent = `Connected to ${household} at ${connection.address}. Pages are saved as ${checked.person}.`;
  if (checked.memberships.length === 0) {
    say('Corg has no membership yet. Add one in Corg, in Memberships. Then open this again.');
    return;
  }
  element('membership').replaceChildren(
    ...checked.memberships.map((membership) => {
      const option = new Option(membership.name, membership.id);
      option.selected = membership.id === membershipId;
      return option;
    }),
  );
  element('membership-choice').hidden = checked.memberships.length < 2;
  element('save').disabled = false;
  element('several').disabled = false;
}

/** The tab this window was opened on. */
async function currentTab() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  return tab;
}

/** Keeps the membership a person chose, and gives it. */
async function chosenMembership() {
  const membershipId = Number(element('membership').value);
  await chrome.storage.local.set({ membershipId });
  return membershipId;
}

element('accept').addEventListener('click', async () => {
  await chrome.storage.local.set({ accepted: true });
  await render();
});

element('connect-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  say();
  let connection;
  try {
    connection = { address: normalizeAddress(element('address').value), code: element('code').value.trim() };
  } catch (error) {
    return say(error.message);
  }
  // The browser asks the person, and only for this one address.
  const allowed = await chrome.permissions.request({ origins: [`${connection.address}/*`] });
  if (!allowed) {
    return say('Without that permission, the extension cannot connect to Corg.');
  }
  const checked = await checkConnection(connection);
  if (!checked.ok) {
    return say(checked.message);
  }
  await chrome.storage.local.set({ connection });
  element('code').value = '';
  await render();
});

element('save').addEventListener('click', async () => {
  say();
  element('save').disabled = true;
  await saveDisplayed((await currentTab()).id, await chosenMembership());
  const { saves = [] } = await stored(['saves']);
  listSaves(saves);
  element('save').disabled = false;
});

// Saving several purchases takes longer than this window stays open, so it
// gets a window of its own, for the tab this one was opened on.
element('several').addEventListener('click', async () => {
  await chosenMembership();
  const tab = await currentTab();
  await chrome.windows.create({
    url: chrome.runtime.getURL(`several.html?tab=${tab.id}`),
    type: 'popup',
    width: 460,
    height: 720,
  });
  window.close();
});

element('disconnect').addEventListener('click', async () => {
  const { connection } = await stored(['connection']);
  await chrome.storage.local.remove(['connection', 'membershipId']);
  if (connection) {
    await chrome.permissions.remove({ origins: [`${connection.address}/*`] });
  }
  say('Disconnected. The connection still exists in Corg until you revoke it there.');
  await render();
});

await render();
