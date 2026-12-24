# Follow the GNOME Human Interface Guidelines in the web UI

The web UI follows the [GNOME Human Interface Guidelines](https://developer.gnome.org/hig/) and looks like a libadwaita application, in light and dark. Corg is a self-hosted tool that people leave open beside their desktop apps, and it is mostly lists, forms and a few figures, which is what the HIG's patterns are made for. A written guideline also gives every page, and every review of a page, the same standard to meet. We chose it over a look of our own because we have no designer, and over Material or a CSS framework such as Bootstrap because they bring a build step or a large stylesheet and a look that belongs to no desktop.

The HIG is written for GTK. Where a pattern has no web equivalent, we keep its intent and use the nearest plain HTML and CSS.

## What this means for a page

- **Shell.** Every signed-in page sits in one shell: a sidebar of destinations, a header bar with the page's title and its one primary action, and content held to a readable width. On a narrow screen the sidebar collapses behind a header bar button. Pages for people who are not signed in are a single centred card.
- **Patterns.** Lists of records are boxed lists or tables, settings and forms are grouped rows, figures are cards, an empty list is a status page that says what to do next, and a problem is a banner. A page uses these before inventing a layout.
- **Buttons by meaning.** One suggested action per view. Destructive actions are styled as destructive and ask first, or can be undone. Everything else is a plain or flat button.
- **Colour.** Colours come from the Adwaita palette through named CSS custom properties, such as window, view, header bar, sidebar, card, accent, destructive, success, warning and error. Templates and page styles use the names, never a literal colour. Sizes, radii, weights, tints and transitions are the values of the libadwaita stylesheet, not near ones.
- **Light and dark.** Both are first-class. Dark has no shadows: a surface is told from the one under it by its colour. The UI follows the system setting unless the person chooses Light or Dark, the choice is remembered in the browser, and it is applied before the first paint. Every page is checked in both.
- **Type and spacing.** Adwaita Sans, then Inter, Cantarell and the system font, with nothing fetched from another site. Spacing is in steps of 6px, cards have a 12px radius, and amounts of money are right-aligned in tabular figures.
- **Writing.** Header-style capitalisation for titles and buttons, sentence style for everything else, no full stop on labels, and the words in `GLOSSARY.md`.
- **Access.** Contrast is that of libadwaita, which is below WCAG AA for dimmed text and for the label of a suggested button in light. A person who asks their system for more contrast gets libadwaita's high-contrast values. Every control works from the keyboard with a visible focus ring, an icon never carries meaning alone, and motion respects `prefers-reduced-motion`.
- **Responsive.** Layouts are responsive: every page works from about 360px wide to a desktop window without scrolling sideways, apart from a wide table inside its own scrolling area. We want to be able to package Corg as a progressive web app (PWA) later, installed on a phone as readily as opened on a desktop, so a phone-sized screen is a first-class target and not a fallback. Controls are large enough to use by touch, and nothing depends on hover.

## Consequences

- A change to a page is reviewed against this list, by looking at the page in light and dark and at a narrow and a wide width, not only by reading the diff.
- There is one stylesheet, built from the named colours and shared patterns. A new page should need little or no CSS of its own.
- Icons are our own simple symbolic drawings in the Adwaita manner. We do not copy GNOME's icon files.
- The UI will look most at home on GNOME and plainer elsewhere. We accept that.
- Packaging as a PWA is not done yet. It should later need only a manifest, icons and a service worker, not a second layout.
- It stays within [ADR 0004](0004-render-the-web-ui-on-the-server.md): no front-end framework and no build step.
- The browser extension's popup and windows follow the same guidelines as far as their small size allows.
