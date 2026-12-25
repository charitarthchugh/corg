// What the extension does in a tab a person pressed its button on.

import { save } from './corg.js';

const KEPT_SAVES = 10;

/** Captures the receipt or order that a tab displays. */
export async function captureTab(tabId) {
  try {
    const [injected] = await chrome.scripting.executeScript({
      target: { tabId },
      files: ['capture.js'],
    });
    return injected.result ?? { ok: false, message: 'The extension could not read the page.' };
  } catch {
    return { ok: false, message: 'The extension cannot read this tab. Open the receipt or order on costco.com first.' };
  }
}

/**
 * Saves the receipt or order that a tab displays to the connected
 * installation, and lists it among what this browser saved. Gives what
 * `save` gives.
 */
export async function saveDisplayed(tabId, membershipId) {
  const { connection } = await chrome.storage.local.get(['connection']);
  const captured = await captureTab(tabId);
  const result = captured.ok
    ? await save(connection, captured, membershipId)
    : { status: 'failed', message: captured.message };
  const { saves = [] } = await chrome.storage.local.get(['saves']);
  await chrome.storage.local.set({ saves: [{ ...result, at: Date.now() }, ...saves].slice(0, KEPT_SAVES) });
  return result;
}
