# EdgePane | Machine access design

Design handoff for Home, saved Login and Manage. The three concept images show the same set of example profiles. Example names, initials, addresses and times are illustrative. Build controls as native app components. Supply three locally bundled, licensed wallpaper assets with matching thumbnails before shipping. Never use the screenshots as the UI.

## One place, three states

Keep Home mounted across chooser, Manage and sign-in. Preserve the originating mode, filters, scroll offset and focused profile ID when closing a sheet or returning from sign-in. Done returns from Manage to the chooser. Escape closes the topmost menu or sheet first, then clears search, then returns to the previous view. Keep Settings, theme and existing app shortcuts available.

| User intent | Behaviour |
| --- | --- |
| First launch | Show Add machine and Import together. Distinguish loading and a failed profile read with Retry from a genuinely empty collection. |
| One saved machine on cold launch | Show its sign-in view with All machines available. For a saved credential offer Open without initiating a network request on launch. Never redirect again when returning home. |
| Several machines | Focus the last active open machine, otherwise the most recently used one. Order pinned first, then last used descending, then name. Freeze order while navigating. |
| Resume | Single click or Enter on a healthy open session calls onEnter directly. Preserve windows. No new connection. A disconnected session shows Reconnect instead. |
| Open saved | Use App.quickConnect and its existing vault flow. Show Opening on the selected preview and suppress duplicate submits. On success restore that profile's workspace. If input is required, expand the preview into sign-in. |
| Switch | Returning to All machines leaves sessions running. Disconnect is explicit. Keep the desktop switcher in sync with names, wallpaper thumbnails and activity. |

## Chooser

Use a centred grid, maximum 1160 px wide at normal desktop sizes, 24 px gaps, 16:10 previews, 16 px corners, 3 px lavender focus outline with a 4 px offset. One to three machines stay centred at a maximum width of 360 px each. For larger sets use a vertically scrolling grid, minimum tile width 240 px, up to five columns on wide displays. Keep search reachable while scrolling. Do not introduce a horizontal carousel. Names sit below previews, 22/28 px semibold, activity 15/22 px. Green dot plus Open now means an existing healthy session only. Otherwise show relative last use or Never opened. Show account and host for duplicate names, including port when needed.

Type to filter by name, host, account or tag. Slash focuses search outside editable controls. Arrow keys move spatially within the grid. Enter opens only the focused result. The footer verb follows focus. Give the menu button its own accessible name and prevent it opening the machine. Pin, wallpaper and Manage this machine live here. Empty search offers Clear search. Keep the previous selection by ID across filter changes where possible.

## Sign-in

Carry the same image through preview, sign-in and desktop. Use centre crop, a dark lower gradient and local scrim behind the identity stack. At 1440 x 900 use an 88 px avatar, 40/48 px machine name, 18 px display name, 14 px account and host, and 360 x 48 px credential control. Use actual account initials if no local display name is set. Show nondefault ports. Sign-in options reveals the existing authentication and optional sudo controls. Password, key passphrase, agent and vault unlock have distinct prompts. Never ask for a dummy password. Keep first-use fingerprint review, jump host identity and changed-key blocking intact.

On failure retain identity and focus the relevant control. Clear a rejected secret. Explain unreachable hosts with Retry and Edit machine. Returning cancels pending UI navigation. Dispose of any late successful connection that has no owner. Clear transient sign-in fields when switching profiles. Do not store secrets in presentation preferences.

## Manage

Use a 1200 px maximum content width, 32 px outer gutters, 44 px toolbar controls, 88 px minimum rows and 88 x 55 px thumbnails. Search and tag filter combine. Row menu offers Edit machine, Change wallpaper, Manage tags and Disconnect for open sessions or Forget machine for saved ones. Forget confirms account, host and removal of the saved workspace. Explain that the remote machine remains intact. Add and Edit use the same sheet with name, host, account and authentication, with port, jump host and accent under More options. Keep Import available.

Checkboxes select only. Header selects filtered results, with a mixed state for partial selection. Clear selection on filter changes and Done. Show a sticky action bar only when selected. Reuse FleetApply for commands and updates. Review exact account and host targets, tags and which machines require connection before execution. Never silently include hidden rows. Keep per-machine progress and failures visible. Below 820 px stack toolbar controls and move account and tags under the name. Retain checkboxes, activity and row menu.

## Engineering and acceptance

- src/views/Home.tsx owns view state. Derive one entry per profile from sessions and saved profiles using profileId. Preserve standalone sessions and existing selection keys for fleet actions. Keep tag storage intact.
- src/App.tsx owns connection attempts and session activation. Record last use only after successful activation. Scope pin, wallpaper ID, optional display name and last-use time to data folder and profile ID. Clear on forget and reload on data-folder change. Invalidate cached credentials when editing authentication or destination.
- src/views/Login.tsx separates the returning identity view from setup. Reuse existing trust, vault and jump handling. src/styles/glass.css retains the current gradients as fallback. Use the same wallpaper resolver in src/os/Desktop.tsx.
- Use existing theme tokens and native fonts. Keep text contrast at least 4.5 to 1. Use opaque surfaces under reduced transparency, visible keyboard focus, labelled icon controls and live status announcements. Animate preview expansion for 220 ms, fade identity in over 140 ms, skip motion when requested.
- Verify at 800 x 600, 1280 x 720 and 1440 x 900, including 200% text zoom, Windows and macOS. Verify zero, one, three and fifty profiles, duplicates, long names, missing image, keyboard-only use, locked vault, failed login, changed host key, cancelled attempts, data-folder switch, reconnect and selection after filtering. Verify one activation creates at most one session and a resumed session retains its workspace.
