# Serve MCP with the official Rust SDK

Corg is an MCP server at `/mcp`, on the same port as the pages and the API. It is built on `rmcp`, the official Rust SDK of MCP, which Corg mounts in the Axum router as a Tower service. A tool is a mirror of an API route: it calls the method of `Corg` that the route calls and answers with the JSON that the route answers with. An AI client proves who it works for with a connection code, as the browser extension does, and a code works for one kind of client only.

Every request stands alone. Corg keeps no MCP session, opens no stream and sends nothing that was not asked for.

## Considered Options

- **Write the protocol by hand.** One POST with JSON-RPC is small. But revision 2026-07-28 of MCP dropped the `initialize` handshake for metadata in every request and in its headers, and clients of the older revisions still open with the handshake. `rmcp` serves both, and follows the next revision without Corg.
- **A second program that speaks MCP over stdio and calls the API.** Rejected: it is one more thing to install and to keep in step, and it needs a credential that reaches the whole API.
- **Authorize with OAuth, as MCP specifies for HTTP.** Rejected for now: a household has no authorization server. A connection code is a Bearer credential that a person makes and revokes in Corg, and every MCP client can send one in a header.
- **Sessions, for a stream of changes to the client.** Rejected: no tool needs one, and a request that carries its own code is refused the moment the code is revoked.
- **Let a tool do more than its API route, or less.** Rejected: one rule in `src/app/` serves the page, the API route and the tool. What an AI client must not do has no tool at all.

## Consequences

- `rmcp` is at 3.x and its major versions follow the revisions of MCP, so an upgrade can require code changes. The tools use its macros, and their input schemas come from `schemars`.
- The input types in `src/app/` derive `JsonSchema`, and their doc comments are what an AI client reads as the description of each argument. They are written for that reader, in the glossary's terms.
- A new API route for a Member gets its tool by hand. A test lists every tool by name, so a tool is added or left out on purpose.
- A tool that refuses answers with a tool result marked as an error, with the body the API route gives. Only what is wrong with the protocol is a protocol error.
- A document goes to a tool as base64 in its arguments, so a request to `/mcp` can be a third larger than the largest document.
- Corg does not check the `Host` of a request to `/mcp`, because a household reaches it under a name Corg does not know. A request does nothing without a connection code, which a page of another site does not have. Corg refuses a request whose `Origin` is not its own address.
- An AI client reads what it is given and acts on it. What it must never do, such as permanent removal, is not behind a rule that a tool checks: there is no tool for it.
