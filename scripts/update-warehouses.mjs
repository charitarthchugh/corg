#!/usr/bin/env node
// Rebuilds src/warehouses.tsv, the list of Costco US warehouses that the
// purchase form offers.
//
//   scripts/update-warehouses.mjs [folder to keep the fetched pages in]
//
// It reads the warehouse pages that costco.com names in its public sitemap,
// one page per warehouse, about two a second, and takes the warehouse's
// name, city, state and number from each. A page already in the folder is
// not fetched again. Needs Node.js 20 or newer.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SITEMAP = 'https://www.costco.com/sitemap_lw_l_001.xml';
const AGENT = 'Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0';
const list = path.join(path.dirname(fileURLToPath(import.meta.url)), '..', 'src', 'warehouses.tsv');
const pages = process.argv[2] ?? fs.mkdtempSync(path.join(os.tmpdir(), 'costco-warehouses-'));
fs.mkdirSync(pages, { recursive: true });

async function fetched(url) {
  const response = await fetch(url, { headers: { 'User-Agent': AGENT, Accept: 'text/html,application/xml' } });
  if (!response.ok) {
    throw new Error(`${url} answered ${response.status}`);
  }
  return response.text();
}

/** "SAINT LOUIS PARK" as "Saint Louis Park". */
function titled(text) {
  return text.toLowerCase().replace(/(^|[\s.'-])(\p{L})/gu, (_, before, letter) => before + letter.toUpperCase());
}

/** The structured data of this type on a warehouse's page. */
function described(html, type) {
  for (const [, json] of html.matchAll(/<script[^>]*application\/ld\+json[^>]*>([\s\S]*?)<\/script>/g)) {
    try {
      const data = JSON.parse(json);
      if (data['@type'] === type) {
        return data;
      }
    } catch {
      // Another script's data, which this does not need.
    }
  }
  return null;
}

const sitemap = await fetched(SITEMAP);
const slugs = [...sitemap.matchAll(/warehouse-locations\/([a-z0-9-]+-\d+)\.html/g)].map((match) => match[1]);
const warehouses = [];
for (const slug of slugs) {
  const file = path.join(pages, `${slug}.html`);
  if (!fs.existsSync(file)) {
    fs.writeFileSync(file, await fetched(`https://www.costco.com/warehouse-locations/${slug}.html`));
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  const html = fs.readFileSync(file, 'utf8');
  const address = described(html, 'LocalBusiness')?.address;
  const name = described(html, 'BreadcrumbList')?.itemListElement?.at(-1)?.name;
  if (!address?.addressLocality || !address.addressRegion || !name) {
    throw new Error(`${slug}: the page does not describe a warehouse as expected`);
  }
  if (address.addressCountry !== 'US') {
    continue;
  }
  warehouses.push({
    number: Number(slug.match(/-(\d+)$/)[1]),
    name: name.replace(/ Warehouse$/, '').trim(),
    city: titled(address.addressLocality.trim()),
    state: address.addressRegion.trim().toUpperCase(),
  });
}
warehouses.sort((a, b) => a.number - b.number);
const lines = warehouses.map((w) => [w.number, w.name, w.city, w.state].join('\t'));
fs.writeFileSync(list, `number\tname\tcity\tstate\n${lines.join('\n')}\n`);
console.log(`${warehouses.length} warehouses written to ${path.relative(process.cwd(), list)}`);
