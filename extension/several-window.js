// Starts the window for saving several purchases. The extension's button
// opens it with the Costco tab it was pressed on.

import { showSeveral } from './several.js';

await showSeveral(document, Number(new URLSearchParams(location.search).get('tab')));
