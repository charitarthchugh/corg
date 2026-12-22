# Render the web UI on the server

The web UI stays in Rust: Askama templates render HTML on the server, and htmx updates parts of a page. Corg is mostly forms and lists, which this suits. We chose it over Leptos and Dioxus because it is simpler and Askama is more widely used, and over React because we want to avoid a separate JavaScript front end.

## Consequences

- Web pages and the HTTP API call the same application code. Rules and permissions belong there, not in page or API handlers.
- A highly interactive, app-like UI would be harder to build this way.
- The browser extension still needs some JavaScript or TypeScript, because browser extension APIs are JavaScript.
