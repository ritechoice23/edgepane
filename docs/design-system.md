# EdgePane design system

EdgePane is a desktop for one server at a time. The design has one job beyond looking good: **you should always know which server and account you are working on.** Everything else stays quiet so that signal is clear.

The source of truth is [`src/styles/tokens.css`](../src/styles/tokens.css). This page explains how to use it.

## Principles

1. **Identity, not decoration.** Each server owns one colour. It appears in four fixed places and nowhere else (see *Server identity*). Content, buttons and text stay neutral.
2. **Tokens only.** Component CSS never contains a raw colour, shadow, z-index or one-off radius. If no token fits, add one to `tokens.css` and document it here.
3. **Both themes, always.** A token exists in dark and light or it does not exist. Light is not an afterthought: it is checked in the same test.
4. **Readable by default.** Contrast is enforced by a test, not by taste. Motion respects the OS setting. Colour is never the only carrier of meaning.
5. **Quiet chrome.** Flat, opaque surfaces for tools (windows, menus, the dock). Glass is reserved for the wallpaper layer (Home, sign-in, sheets).

## Layers

| Layer | Where | Rule |
|---|---|---|
| 1. Scales | the plain `:root` block | type, space, shape, motion, depth. Same in both themes. |
| 2. Semantic colour | `[data-theme="dark"]` and `[data-theme="light"]` | surfaces, text, lines, status. Components read only these. |
| 3. Server identity | `[data-accent="…"]` | `--server-accent` and its tints, per server. |

## Scales

- **Type:** `--fs-xs … --fs-display` (11, 12, 13, 15, 18, 22, 34 px), `--fw-*`, `--lh-tight`, `--lh-base`. Section labels are sentence case, never shouted.
- **Space:** `--sp-1 … --sp-6` on a 4 px grid. `--gut` (16 px) is the standard page gutter.
- **Shape:** `--r-sm` 6, `--r-md` 8, `--r-lg` 12, `--r-xl` 16, `--r-win` 8 (windows are tighter than cards), `--r-pill`.
- **Control rhythm:** `--h-ctl` 28, `--h-sm` 22, `--h-bar` 28 (top bar), `--h-title` 36 (window title), `--bar-edge` 2 (accent lines: dock underline, sign-in card).
- **Motion:** `--dur-1` 90 ms (hover), `--dur-2` 160 ms (open, focus), `--dur-3` 240 ms (large surfaces), `--ease`. With *reduce motion* on, all collapse to zero and animations run once; spinners keep turning.
- **Depth:** one z-index order, `--z-dock` up to `--z-tip`. Windows count up from 1 inside the desktop and always sit under the dock.
- **Elevation:** `--elev-0 … --elev-2`, `--elev-bar`, `--elev-icon`, `--well`. Shadows are black at fixed strengths.

## Semantic colour

- **Surfaces:** `--bg`, `--surface` (window body), `--surface-2` (title bars, menus, toolbars), `--surface-3`, `--glass*` (wallpaper layer only).
- **Text:** `--text` (7:1), `--text-2` (4.5:1), `--text-3` (3:1, metadata only, never the only carrier of meaning).
- **Lines and fills:** `--hair`, `--hair-strong`, `--fill`, `--fill-hover`, `--fill-active`.
- **Brand blue:** `--accent` is a *fill* (white text on it passes 4.5:1). `--accent-text` is the same hue as *text or a link*. `--accent-fg` goes on the fill. Do not use `--accent` for text.
- **Status:** `--ok`, `--warn`, `--bad` (text and solid fills), `--*-bg` (tints), `--*-fg` (text on a solid status fill). An alert always outranks identity: a warning border beats the server accent.
- **On media:** `--on-media` for glyphs over coloured tiles or the wallpaper.

## Server identity

Eight colours: teal, violet, blue, green, amber, rose, orange, cyan. A server gets one automatically (a stable hash of its id, so a fleet spreads across the palette) until its owner picks one in the sign-in form or the server menu. It is stored with the saved server.

Set `data-accent="teal"` on a subtree and `--server-accent`, `--server-accent-soft`, `--server-accent-line` and `--server-accent-fg` resolve for it, in both themes. The desktop sets it on `.os`; Home cards and the sign-in card set it on themselves.

It appears in exactly four places ([`identity.css`](../src/styles/identity.css)):

1. the strip beside the server name in the top bar (a dot appears only when something needs attention);
2. the line under the **active** dock item;
3. the selected desktop icon;
4. the edge of the server's card on Home, and the top edge of its sign-in card.

Do not add a sixth without a reason that is about *knowing which server this is*.

## Patterns

- **Window:** left-aligned title with the app glyph, controls on the right. The focused window is shown by its stronger shadow and bright title; unfocused windows dim the title and glyph. There is no accent line on windows.
- **Dock:** one flat, opaque strip. Minimised windows are dimmed. The focused tool has the accent line.
- **Top bar, left to right:** Home, Show Desktop, All Windows, Search, server switcher; then clock; then Memory, Load, Uptime, notifications, user, power.
- **Menus:** opaque `--surface-2`, hairline border, selection fills with `--accent`.
- **Focus:** a 2 px `--accent` ring on every keyboard-focusable control.

## Guard rails

[`src/styles/tokens.test.ts`](../src/styles/tokens.test.ts) runs with `npm test` and fails the build when:

- a token is defined in one theme and not the other;
- any text/surface pair falls below its contrast minimum, in either theme (body 7:1, secondary 4.5:1, status text and accent text 4.5:1, labels on solid fills 4.5:1, every server accent at least 3:1 on windows and menus);
- the `ACCENTS` list in [`lib/accent.ts`](../src/lib/accent.ts) and the `[data-accent]` rules disagree;
- a component stylesheet contains a raw hex or `rgb()` colour. The limit is zero for every file; a new stylesheet must be added to the list in the test.

## Adding a token

1. Add it to `tokens.css`: theme-free scales to the plain `:root` block, colours to **both** theme blocks.
2. If it is a text or fill colour, add its contrast pair to `tokens.test.ts`.
3. Use it; add a line here if it introduces a new idea.

## Adding a server colour

Add the name to `ACCENTS` and `ACCENT_LABEL` in `lib/accent.ts`, `--ac-<name>` to both themes and a `[data-accent="<name>"]` rule in `tokens.css`. The test checks contrast for you. Note that existing servers without a saved choice may change colour, because the automatic pick depends on the palette size.
