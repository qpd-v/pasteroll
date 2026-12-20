# Pasteroll 0.1.0-beta.28

## In short

- Share chosen clips, Multi-paste selections, or saved Batches with local coding agents via temporary encrypted handoffs (Ctrl+Shift+A).
- New profiles start with Agent access off and zero shared rolls; upgraded configs pause legacy rolls until reviewed and confirmed.
- Local credential protection withholds likely API keys, tokens, and passwords from MCP reads without altering your clipboard history.
- Adds Settings > Agent access, Tray > Search shared items, and brain_list with filters, OCR search, and response limits.

## Details

### Explicit temporary handoffs (`Share with agent...`)

Select one clip, a Multi-paste selection (preserving selection order), or a saved Batch (decoded into structured parts) in the carousel and press `Ctrl+Shift+A` (or right-click **Share with agent...**) to review and confirm a temporary encrypted handoff. By default, handoffs share text and file names only; full file paths, existing local OCR text, full pictures, and source-app metadata each require separate opt-in toggles. Confirming freezes the approved items in encrypted SQLite tables with generation-scoped handles (`h1:1`), a live carousel/tray sharing badge, transactional replacement, a 30-minute default expiry, and immediate revocation via **Clear shared items**, disabling Agent access, deleting a shared source, or clearing history without touching ordinary clipboard history.

### Closed default-Main sharing gap and local credential protection

Fresh profiles now start with Agent access disabled and an empty roll allowlist (`rolls = []`) so enabling Agent access alone shares zero clips. Existing configurations upgrading from unversioned `[brain]` tables pause legacy roll reads until explicitly cleared (`pasteroll brain clear-rolls`) or confirmed (`pasteroll brain confirm` or **Settings > Agent access**). Status responses while disabled or paused never reveal private history counts, roll names, or local paths.

Local credential protection scans shared text, filenames, paths, and OCR for likely API tokens, JWTs, private-key blocks, Bearer headers, connection strings with embedded credentials, password assignments, and sensitive credential filenames, withholding matched items before search matching, truncation, or formatting without altering stored history. Detection is imperfect and screenshots may still show secrets visually even when OCR misses them.

### Upgraded read-only MCP retrieval, Settings UI, and accessible shared-items window

- Adds `brain_list` (bounded metadata and optional short previews, never full PNG bytes, defaulting to the active handoff), optional `scope`, `since_minutes`, `kind`, `source_app` (oracle-safe), and `favorites_only` filters, multi-word AND search across authorized text/filenames/OCR, multi-ID `brain_get` (`ids[]`), total response budgets (`max_response_chars`), oversized-image OCR fallback notices, `pasteroll mcp-schema`, and verified ChatGPT desktop STDIO instructions in `pasteroll mcp-config`.
- Adds a native **Settings > Agent access** dialog (master switch, legacy roll review, active handoff summary and clear, separate permission and limit controls, MCP client setup snippets, and optional shared-items hotkey) plus a normal focusable **Tray > Search shared items...** window while keeping release carousel injected-input protections intact.
- Ships an optional versioned MCP Bundle (`pasteroll-0.1.0-beta.28.mcpb`) that launches the installed local `pasteroll mcp` binary over stdio and fails closed if Pasteroll is missing or ambiguous.

### Platform scope and testing status

This is a Windows-only release (`0.1.0-beta.28`). Linux X11 and experimental GNOME 46 packages remain on `0.1.0-beta.26` (the shared Rust core and CLI changes are in source). Automated `pasteroll-core`, `pasteroll-win`, release-tool, MCPB launcher, live stdio MCP smoke, Windows packaging, About, and `beta.27` to `beta.28` Setup upgrade checks passed; 1 pre-existing `pasteroll-render` and 35 pre-existing `pasteroll-app` multi-paste assertions remain unchanged from `beta.27`. Interactive Windows verification confirmed zero-leak default isolation, single-clip and Multi-paste temporary handoffs, credential withholding, **Settings > Agent access**, and **Tray > Search shared items...** clear/revocation. Clean-machine all-users UAC installation, start-at-sign-in, interactive uninstall data prompt, live ChatGPT Skydive desktop-control acceptance, and Linux packages are NOT TESTED in this release.
