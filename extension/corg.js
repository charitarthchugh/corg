// How the extension talks to a Corg installation. This is the only place
// the extension sends anything, and it sends only to the installation a
// person connected.

/** Reduces what a person typed to where the installation is. */
export function normalizeAddress(typed) {
  let text = typed.trim();
  if (text === '') {
    throw new Error("Enter the address of your Corg installation, such as http://localhost:3000.");
  }
  if (!text.includes('://')) {
    text = `https://${text}`;
  }
  let url;
  try {
    url = new URL(text);
  } catch {
    throw new Error('That is not an address. Enter one such as http://localhost:3000.');
  }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') {
    throw new Error('The address must start with http:// or https://.');
  }
  return url.origin;
}

async function send(connection, route, options = {}) {
  // No cookies go along: the connection code is all the extension has.
  return fetch(`${connection.address}/api${route}`, {
    ...options,
    credentials: 'omit',
    cache: 'no-store',
    headers: { authorization: `Bearer ${connection.code}` },
  });
}

async function errorOf(response) {
  try {
    const body = await response.json();
    if (typeof body.error === 'string') {
      return body;
    }
  } catch {
    // Not Corg's answer: fall through.
  }
  return { error: `Corg answered with an error (${response.status}).` };
}

const unreachable = (connection) =>
  `The extension could not connect to Corg at ${connection.address}. Make sure that the address is correct and that Corg is in operation.`;

/**
 * Asks the installation who the connection is for. Gives
 * `{ ok: true, person, householdName, memberships }` or `{ ok: false, message }`.
 */
export async function checkConnection(connection) {
  let response;
  try {
    response = await send(connection, '/extension');
  } catch {
    return { ok: false, message: unreachable(connection) };
  }
  if (!response.ok) {
    const message =
      response.status === 404
        ? `There is no Corg at ${connection.address}, or it is too old for the extension.`
        : (await errorOf(response)).error;
    return { ok: false, revoked: response.status === 401, message };
  }
  const body = await response.json();
  return {
    ok: true,
    person: body.person,
    householdName: body.household_name,
    memberships: body.memberships,
  };
}

/**
 * Saves a captured page, through the same import as an upload. Gives
 * `{ status, message, link }`, where status is "saved", "needs_review" or
 * "failed" and link leads to the record, or to where it can be entered by
 * hand.
 */
export async function save(connection, captured, membershipId) {
  const form = new FormData();
  if (membershipId !== undefined && membershipId !== null) {
    form.set('membership_id', String(membershipId));
  }
  const page = new Blob([captured.html], { type: 'text/html' });
  form.set('file', page, `costco-${captured.kind}.html`);

  let response;
  try {
    response = await send(connection, '/imports', { method: 'POST', body: form });
  } catch {
    // Corg can refuse a save before it has received all of it, which looks
    // like a broken connection. Asking who the connection is for tells
    // the two apart.
    const checked = await checkConnection(connection);
    const message = checked.ok ? `Corg at ${connection.address} did not receive the page. Try again.` : checked.message;
    return { status: 'failed', message };
  }
  if (!response.ok) {
    const body = await errorOf(response);
    const link = body.enter_by_hand ? connection.address + body.enter_by_hand : undefined;
    return { status: 'failed', message: body.error, link };
  }

  const body = await response.json();
  const isReturn = body.return !== undefined;
  const saved = isReturn ? body.return : body.purchase;
  const what = isReturn ? 'return' : saved.kind === 'online' ? 'Online Order' : 'Warehouse Purchase';
  const link = `${connection.address}/${isReturn ? 'returns' : 'purchases'}/${saved.id}`;
  let message;
  if (body.outcome === 'in_trash') {
    const message = `This ${what} is in Corg's Trash, so the extension did not save it again. Restore it from Trash in Corg.`;
    return { status: 'failed', message, link: `${connection.address}/trash` };
  }
  if (body.outcome === 'already_imported') {
    message = `Corg already had this ${what}. Corg changed nothing.`;
  } else if (body.outcome === 'updated') {
    message = `Corg already had this ${what}. ${[...body.changed, ...body.left_alone].join(' ')}`.trim();
  } else {
    message = `Saved the ${what}.`;
  }
  if (saved.needs_review) {
    const note = saved.review_note ? ` ${saved.review_note}` : '';
    return { status: 'needs_review', message: `${message} It Needs Review before it counts.${note}`, link };
  }
  return { status: 'saved', message, link };
}
