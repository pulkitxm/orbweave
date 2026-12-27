# orbweave design language

This is the rulebook for every orbweave surface: the browser chrome (sidebar, Spaces switcher, tab rows, folders, URL pill, command bar, peek and split view, find bar, toasts, permission and agent approval prompts, agent activity indicators, downloads panel, settings page) and the website (docs layout, home page, tables, code, search palette). The chrome and the site share one token file, one set of components and one review process. A change that breaks a rule here needs a written reason in its review, or it does not land.

## Principles

1. **Quiet by default.** The page is the product. Chrome stays neutral, uses one accent and gets out of the way.
2. **Space before lines.** Grouping comes from spacing. A divider appears only where space alone cannot separate groups.
3. **One way to look, many ways to reach.** Each job has one component. Each action is one named command in the registry, reachable from the command bar, the menu, a shortcut where justified and agent tools.
4. **Keyboard first.** Everything a pointer can do, the keyboard can do. Keyboard-driven changes are instant.
5. **Motion explains, never decorates.** The more often something is seen, the less it moves. Nothing loops while idle.
6. **Nothing jumps.** Space is reserved from the first frame. Loading, empty and error states keep the same box as content.
7. **Accessible is the baseline.** Contrast, focus, names and reflow are checked on every screen in both appearances, not later.
8. **Plain words.** Sentence case, verbs on buttons, no exclamation marks, never the em-dash character.

## Layout

### Spacing scale

All padding, margin and gap values come from this scale. Raw pixel spacing in component CSS fails review. The 2, 6 and 10 px steps exist only to align icons optically.

```css
--space-0: 0;     --space-px2: 2px;  --space-1: 4px;   --space-px6: 6px;
--space-2: 8px;   --space-px10: 10px; --space-3: 12px; --space-4: 16px;
--space-5: 20px;  --space-6: 24px;   --space-8: 32px;  --space-10: 40px;
--space-12: 48px; --space-16: 64px;
```

Related items sit 4 to 8 px apart, groups 16 to 24 px, page sections 32 to 48 px. Nav items and menu items are never separated by dividers. A divider is `1px solid var(--border-subtle)` between groups only.

### Breakpoints

Defined once, reused everywhere. A component never invents its own.

| Name | Range | Gutter |
|---|---|---|
| compact | under 720px | 16px |
| medium | 720 to 1023px | 24px |
| expanded | 1024 to 1279px | 24px |
| wide | 1280px and up | 24px (docs: 32px) |

Layout changes reveal, stack or move content. A function never disappears at a size, only how much of it is visible at once.

### Widths

```css
--w-prose: 70ch;       --w-form: 44rem;  --w-article: 48rem;
--w-content: 61.25rem; --w-site: 90rem;  --header-h: 56px;  --sidebar-w: 240px;
```

Prose keeps lines between about 45 and 75 characters. `--w-form` caps settings, forms and prompts. `--w-article` is the docs column, wide tables and code included. `--w-content` holds home page bands inside the `--w-site` container.

Every page and the chrome reflow at 320 CSS px wide without horizontal page scrolling and survive 200% text zoom without clipped or overlapping text. Only code blocks and data tables scroll sideways, inside their own container. Use `rem` for font sizes, `min-width: 0` on flex and grid children, `overflow-wrap: anywhere` for long URLs, and no fixed heights on text containers.

### Symmetry

- Content narrower than its container is centered, never pinned to the leading edge with a void on the trailing side.
- A page header lives in the same centered column as the content under it.
- Empty states are centered on both axes of their region.
- A card grid never leaves one card alone on its last row. Pick counts that divide evenly at every breakpoint (`count % columns != 1`).
- Nothing critical is reachable only from the bottom edge of a window. Controls at the sidebar foot (Spaces, settings, downloads) also exist as commands with shortcuts.

## Typography

Fonts are the platform's own, through generic keywords. At most two families on any surface. No bundled typefaces.

```css
--font-sans: system-ui, sans-serif;
--font-mono: ui-monospace, Menlo, Consolas, "Liberation Mono", monospace;
```

### Chrome ramp

| Token | Size / line | Use |
|---|---|---|
| `--type-xs` | 11/14px | Badges, shortcut hints. The minimum. |
| `--type-sm` | 12/16px | Secondary labels, tooltips |
| `--type-base` | 13/18px | Tab titles, menu items, inputs, URL pill |
| `--type-md` | 15/20px | Section titles, command bar field |
| `--type-lg` | 17/22px | Dialog titles |

### Site ramp

| Element | Size / line | Weight |
|---|---|---|
| Body | 1rem / 1.625 (16/26px) | 400 |
| Small, meta | 0.875rem / 1.25rem | 400 |
| Caption, footer (minimum) | 0.75rem / 1rem | 400 |
| h4 | 1.125rem / 1.5rem | 600 |
| h3 | 1.25rem / 1.75rem | 600 |
| h2 | 1.5rem / 1.25, hairline on top | 600 |
| h1 (one per page) | 2.5rem / 1.15 | 700 |
| Hero display | clamp(2.5rem, 6vw, 4.5rem) / 1.05 | 700 |
| Code | 0.875rem / 1.6 | 400 |

- Weights are 400, 600 and 700. Never thin or light weights at text sizes. Hierarchy comes from weight and text color first, size second.
- Tracking is `-0.02em` only at 2rem and up. Everything else keeps default tracking. No all-caps for emphasis. The `eyebrow` label is the one exception, at `letter-spacing: 0.04em`.
- Monospace is for code, paths, identifiers and keys. The URL pill stays in sans. Numbers that change in place (counts, progress, sizes) use `font-variant-numeric: tabular-nums`.
- Headings use `text-wrap: balance` and `scroll-margin-top: calc(var(--header-h) + var(--space-6))`.

## Color and materials

Every color is a semantic role. Components reference roles only, never hex. A role is never borrowed for another meaning: no border color as text, no link color on text that does nothing. Both appearances are complete. Dark is never pure black and builds depth with lighter surfaces, not heavier shadows.

The accent is orbweave indigo: one hue for the primary button, current selection, focus ring and links.

| Token | Light | Dark | Role and contrast |
|---|---|---|---|
| `--bg` | #ffffff | #111113 | Page and window background |
| `--surface` | #f4f4f5 | #19191c | Sidebar, code blocks, table headers |
| `--surface-raised` | #ffffff | #232327 | Menus, popovers, cards, dialogs |
| `--surface-sunken` | #efeff1 | #0b0b0c | Wells, input fills. No tertiary or status text on it. |
| `--control` | rgb(0 0 0 / 0.05) | rgb(255 255 255 / 0.07) | Neutral button fill |
| `--control-hover` | rgb(0 0 0 / 0.10) | rgb(255 255 255 / 0.13) | Hover and selected fill |
| `--text` | #18181b | #ededef | 17.7:1 on bg, 16.1:1 on surface (light); 16.1:1 on bg, 13.4:1 on raised (dark) |
| `--text-secondary` | #52525b | #a1a1aa | 7.7:1 on bg, 6.7:1 on sunken (light); 7.4:1 on bg, 6.1:1 on raised (dark) |
| `--text-tertiary` | #6b6b74 | #8b8b94 | 5.3:1 on bg, 4.8:1 on surface (light); 5.6:1 on bg, 4.6:1 on raised (dark) |
| `--border-subtle` | #e4e4e7 | #2a2a2e | Dividers and surface edges. Decorative, not a control boundary. |
| `--border-control` | #8a8a93 | #71717a | Input and toggle boundaries: 3.4:1 on bg (light), 3.9:1 (dark) |
| `--accent` | #4f46e5 | #5b54e8 | Primary fill. Accent text on it: 6.3:1 light, 5.4:1 dark |
| `--accent-hover` | #4338ca | #655eeb | Primary hover. Accent text on it: 7.9:1 light, 4.8:1 dark |
| `--accent-text` | #ffffff | #ffffff | Text and icons on accent fills |
| `--link` | #4338ca | #a5b4fc | 7.9:1 on bg (light), 9.5:1 (dark) |
| `--focus-ring` | #4f46e5 | #818cf8 | 6.3:1 on bg (light), 6.3:1 on bg and 5.3:1 on raised (dark) |
| `--ok` | #15803d | #4ade80 | 5.0:1 on bg (light), 10.8:1 (dark) |
| `--text-quiet` | #51515a | #babac1 | Quiet text on the sidebar, 4.5:1 or more on every Space tint |
| `--warn-text` | #8b3900 | #fbbf24 | Warning text on the sidebar tint |
| `--danger-text` | #a8050e | #ffa19d | Danger text on the sidebar tint |
| `--warn` | #b45309 | #fbbf24 | 5.0:1 on bg (light), 11.3:1 (dark) |
| `--danger` | #c81e1e | #f87171 | 5.7:1 on bg (light), 6.8:1 (dark) |
| `--info` | #1d4ed8 | #60a5fa | 6.7:1 on bg (light), 7.4:1 (dark) |
| `--selection` | color-mix(in srgb, var(--accent) 22%, transparent) | same | Text selection |
| `--backdrop` | rgb(0 0 0 / 0.4) | rgb(0 0 0 / 0.4) | Behind dialogs, peek and drawers |

Code syntax colors sit on `--surface` and pass 4.5:1 in both appearances:

| Token | Light | Dark |
|---|---|---|
| `--code-keyword` | #7c3aed (5.2:1) | #c4b5fd (9.5:1) |
| `--code-string` | #0f766e (5.0:1) | #5eead4 (11.9:1) |
| `--code-number` | #b45309 (4.6:1) | #fcd34d (12.2:1) |
| `--code-comment` | #6b6b74 (4.8:1) | #8b8b94 (5.2:1) |

Contrast rules:

- Text under 24px regular or 18.66px bold needs 4.5:1. Large text needs 3:1. Body prose targets 7:1. Control boundaries that identify a control and the focus ring need 3:1 against what is next to them. Disabled controls are exempt but still look present.
- Status colors are fixed: green ok, amber warn, red danger, blue info. They never follow the accent or a Space color, and status is never color alone: it always has an icon shape or a text label. Status tints for backgrounds: `color-mix(in srgb, var(--ok) 12%, var(--bg))`.
- A Space color marks identity only: the Space icon, the Space indicator and a sidebar tint of `color-mix(in oklab, var(--space-color) 8%, var(--surface))` (12% in dark). It never fills buttons, selection or status. Recheck `--text` and `--text-secondary` against the tint of every preset Space color.
- Replacement values must keep these ratios. Verify with an automated checker in light, dark and `prefers-contrast: more`.

### Appearance switching

- `:root { color-scheme: light dark; }`. Dark tokens live under `@media (prefers-color-scheme: dark)` and `[data-theme=dark]`. The chrome follows the operating system live and has no in-app appearance setting.
- The site offers Light, Dark and System, defaulting to System. An inline `<head>` script sets `data-theme` on `<html>` from `localStorage` key `orbweave-theme` before first paint. System removes the attribute. `<meta name="theme-color">` is set per scheme.
- During the switch, add `data-theme-switching` to `<html>` for one frame with `[data-theme-switching] * { transition: none !important; }`.
- `prefers-contrast: more`: `--border-subtle` becomes `--border-control`, `--text-secondary` becomes `--text`, float material becomes opaque.
- `forced-colors: active`: use system color keywords. Selection uses `Highlight` and `HighlightText`, focus uses `outline: 2px solid CanvasText`.

### Materials and elevation

- **Opaque** is the default: pages, cards, rows, docs content.
- **Float** is the only translucent material, reserved for the control layer floating over content: command bar, menus, popovers, the site header after scroll, and the sidebar when it overlays the page.

```css
.float {
  background: color-mix(in srgb, var(--surface-raised) 84%, transparent);
  backdrop-filter: blur(16px) saturate(1.3);
}
@supports not (backdrop-filter: blur(1px)) { .float { background: var(--surface-raised); } }
@media (prefers-reduced-transparency: reduce) { .float { backdrop-filter: none; background: var(--surface-raised); } }
```

Text on float passes 4.5:1 against the worst-case backdrop.

- Surfaces are separated by a 1px `--border-subtle` hairline first. Shadows are for floating, transient surfaces only, and every floating surface also has the hairline.
- `--shadow-sm`: `0 1px 2px rgb(0 0 0 / 0.12)` for raised chips. Dark doubles the alpha.
- `--shadow-lg`: `0 1px 2px rgb(0 0 0 / 0.14), 0 8px 32px rgb(0 0 0 / 0.18)` for menus, popovers, command bar, dialogs and screenshots. Dark doubles the alpha.
- Modals, peek and drawers dim what is behind them with `--backdrop`.

## Radii

| Token | Value | Use |
|---|---|---|
| `--radius-xs` | 4px | Badges, `kbd`, inline code |
| `--radius-sm` | 6px | Inputs, small buttons, segments, tooltips |
| `--radius-md` | 8px | Buttons, tab rows, menu items, list rows |
| `--radius-lg` | 12px | Cards, menus, popovers, callouts, tables, code blocks |
| `--radius-xl` | 16px | Command bar, search palette, dialogs, peek |
| `--radius-full` | 9999px | URL pill, switches, avatars, primary pill on the site |

- **Concentric.** An inner radius equals the outer radius minus the inset: `calc(var(--radius-lg) - var(--space-1))`. A 12px menu with a 4px inset has 8px items; a 16px command bar with an 8px inset has 8px rows. Never repeat the parent radius on an inset child.
- **Square where things meet.** Web content is flush and square against the window. Split panes, joined segments and split buttons are square on shared edges. Full-bleed bars have radius 0.

## Components

Every clickable control has a hover fill, a stronger pressed fill and a focus ring. Hover changes only background, color or opacity: nothing lifts, grows a shadow or changes size. Hover styles apply under `@media (hover: hover) and (pointer: fine)`. Toggles, sliders, fields and segmented controls show state through their own visuals and get no hover fill.

### Buttons

| Role | Look | Rule |
|---|---|---|
| Primary | `--accent` fill, `--accent-text` | One per view, toolbar or dialog. The main forward action. |
| Secondary | `--control` fill, `--text` | Everything else that needs a button shape |
| Quiet | No fill until hover | Toolbar text actions, low emphasis |
| Danger | `--danger` text on `--control` | Destructive. Never the default, never autofocused. |
| Icon | `--icon` glyph in a 28px target, no border | Needs an accessible name and a tooltip |

`--icon` is 16px and grows with the text size up to 20px. Icons and favicons both use it.

- Heights: `--control-h-sm` 24px, `--control-h` 32px, `--control-h-lg` 40px. No target is smaller than 24 by 24 px, or 44 by 44 px under `pointer: coarse` (see Touch). Padding inline 12px (16px at lg). Weight 600 at `--type-base` in chrome, 0.875rem on the site.
- Pressed: push buttons `transform: scale(0.97)`. Rows and large surfaces use a pressed fill instead.
- Disabled: `aria-disabled="true"`, `opacity: 0.4`, no hover or pressed state, stays in place. Back and forward at the ends of history stay visible and dimmed.
- Adjacent icon buttons have contiguous hit areas (`gap: 0`, padding inside each) so hover never flickers in a gap.

### Touch

- The size tokens in `tokens.css` are the only source of sizes that depend on the pointer. One `@media (pointer: coarse)` block on `:root` changes them; components use the tokens and hold no 44px of their own. `ui.js` reads the same tokens to place the page area, so a bar and the room kept for it always agree.

| Token | Mouse | Coarse | Used for |
|---|---|---|---|
| `--control-h-sm`, `--control-h`, `--control-h-lg` | 24, 32, 40px | 44px | Buttons, fields, rows, the sidebar top and foot |
| `--line-h` | 28px | 44px | Section heads, menu items |
| `--target`, `--target-sm` | 28, 24px | 44px | Icon buttons, Space buttons |
| `--find-h` | 36px | 48px | Find bar |
| `--lane-row` | 44px | 56px | One row of the lane above the page |
| `--bar-h`, `--pip-bar-h` | 40, 32px | 48, 44px | Quick window bar, peek headers |
| `--sidebar-min` | 200px | 264px | Narrowest sidebar. A smaller saved width is kept and comes back with the mouse. |
| `--grip` | 8px | 12px | Sidebar edge |

- Heights that hold text also grow with the text size.
- Nothing depends on hover. The row actions stay visible, and a long press opens the context menu where the engine sends one.
- A finger scrolls the tab list. It drags a tab only after it has held still on it for 300 ms.
- The main pointer can change while the browser runs. The script measures the tokens again and lays out the window without a restart.
- The layout checks run with a mouse and with touch, whatever the machine reports.

### Links

- Prose links: `--link`, underline at `color-mix(in srgb, var(--link) 35%, transparent)`, `text-underline-offset: 0.2em`. Full underline on hover.
- Nav, sidebar and footer links: no underline, `--text-secondary`, `--text` plus `--control` fill on hover. Current page is `aria-current="page"` and styled from that attribute.
- Link text names its destination. External links open in a new tab with `rel="noopener noreferrer"`.

### Cards

- `--surface-raised` on `--bg` or `--surface` on `--surface-raised`, 1px `--border-subtle`, `--radius-lg`, padding `--space-5`.
- A card is one link or no link. Hover changes the fill to `--control-hover` over it. No lift, shadow or scale.
- `.card` holds `<b>` for the title and `<span>` for one supporting line. `.cards` is `grid-template-columns: repeat(auto-fit, minmax(16rem, 1fr))` with `gap: var(--space-4)`.

### Callouts

- `<aside class="callout">` with kind classes `warn` and `tip`. The default is a note.
- Background `color-mix(in srgb, var(--kind) 7%, var(--surface-raised))`, a 3px inset bar on the leading edge in the kind color, a 1px `--border-subtle` ring, `--radius-lg`.
- Kinds: note uses `--info`, tip `--ok`, warn `--warn`. Each starts with an icon and a bold label word so the kind is never color alone.

### Tables

- Wrapped in `.table` with `overflow-x: auto`, `--radius-lg` and a hairline ring. The first column is `position: sticky; inset-inline-start: 0` with an opaque background.
- `<th scope>` on every header. Header row uses `--surface`, weight 600, `text-align: start`, no wrapping. Cell padding 8px 12px, row min height 40px, 1px `--border-subtle` between rows. Text aligns start, numbers align end with tabular figures. Column headings are short nouns in sentence case without ending punctuation.
- Verdict cells pair an icon with a word: `td.yes` reads Yes (check, `--ok`), `td.part` reads Partial (minus, `--text-secondary`), `td.no` reads No (cross, `--text-tertiary`).

### Code blocks

- `<pre data-title data-lang>` on `--surface`, 1px `--border-subtle`, `--radius-lg`, padding `--space-4`, `font: 0.875rem/1.6 var(--font-mono)`, `tab-size: 2`, `overflow-x: auto`. The scrolling body is focusable (`tabindex="0"` with an `aria-label`) so keyboard users can scroll it.
- A caption bar shows the title in `--type-sm` mono and the language in `--type-xs`.
- One icon-only Copy button, 28px, `aria-label="Copy code"` or more specific (`Copy command`). On success the icon swaps to a check and a polite `role="status"` region announces Copied for 2 s. On failure it shows the platform copy shortcut. The button keeps a fixed width across both states.
- Shell prompts are a non-selectable `$ ` in `--text-tertiary`. Inline code: `--surface`, `--radius-xs`, padding 0.125em 0.375em, `overflow-wrap: anywhere`. `kbd` on the site: `--font-mono` at `--type-xs`, `--radius-xs`, 1px `--border-control` bottom edge. `kbd` in the browser: `--font-sans` at `--type-xs` on a `--control` fill, and no fill in menus. Syntax highlighting happens at build time into static spans.

**Badges.** `--type-xs`, weight 600, `--radius-xs`, padding 2px 6px, tinted background at 12% with text in the status color. `.badge.planned` neutral (`--text-secondary` on `--control`), `.badge.building` warn, `.badge.shipped` ok. The word itself carries the meaning.

### Tabs and segmented controls

- In-page tabs switch between closely related panes only, never steps or destinations. Two to six tabs, four or fewer preferred, short nouns, all text or all icons.
- `role="tablist"`, `tab`, `tabpanel`, roving focus with arrow keys, Home and End. One tab selected on first render.
- Active tab: `box-shadow: inset 0 -2px 0 var(--accent)` and `--text`. Inactive: `--text-secondary`.
- Segmented controls hold two to five equal-width options (`grid-auto-flow: column; grid-auto-columns: 1fr`). Docs code tabs remember the last choice in `localStorage`.

### Menus

- `role="menu"`, float material, `--radius-lg`, padding `--space-1`, min width 180px, max width 300px, `--shadow-lg`.
- Items 28px tall, padding inline 8px, `--radius-md`. Frequent items first, destructive last, groups split by a 1px separator with 4px margin.
- Actions are verbs, options are nouns. A label ends in `…` (U+2026) when more input follows. Icons on every item in a group or on none. Shortcuts trail in `--text-secondary`, sans, `--type-xs`.
- One submenu level at most. Disabled items stay rendered. Toggles use a check mark or one label that reflects state.

### Command bar and search palette

- Opens instantly from its registry shortcut in chrome, and from `/` or `Cmd/Ctrl+K` on the site, centered, `top: 16vh`, `width: min(640px, 100vw - 32px)`, `--radius-xl`, float material, `--shadow-lg`.
- Field 48px at `--type-md`. The placeholder names the scope: Search or enter address; Search docs.
- `role="combobox"` with a `listbox`, `aria-activedescendant`, Up, Down, Enter and Escape. Recent items show before typing. Results refine on every keystroke with no animation, grouped under short section labels, most relevant first. An open tab that comes first says Already open at its end, and Search or Go to is always the next row.
- Result rows 36px, `--radius-md` (concentric with the 8px inset), selected row uses `--control-hover`. Shortcuts trail. A clear button appears only when there is text. At most two trailing icons sit in the field.
- No results: `No results for "query"` plus one action, Clear search. The docs index is a static JSON file prefetched on idle; the field is real and focusable before it arrives.
- One surface is open at a time. Opening the command bar, find, downloads or the sidebar closes an open menu or command bar.

### Sidebar

- `--surface`, default width 240px, resizable 200 to 400px by dragging its edge (1:1 tracking). Under 720px window width it collapses into an overlay with `--backdrop`, opened by the sidebar toggle.
- Two levels at most: Space, then folders of tabs. Section labels `--type-sm`, weight 600, `--text-secondary`. No dividers between rows. The Space tint applies to the sidebar background only.
- **Hidden sidebar.** A mouse that rests 150 ms on the window edge shows the sidebar over the page, and it hides when the mouse leaves. The page keeps the keyboard.
- **A new Space is named where its name stands.** The heading turns into a text field, and Enter goes on to the command bar. The context menu of a Space icon renames and deletes it.
- **Spaces switcher.** A row of Space icons at the sidebar foot, 28px targets, the current Space on a selected fill with `aria-current="true"`. Each icon has the Space name as its accessible name and tooltip. Spaces are also reachable from the command bar and by shortcut. Space shortcuts never take `Cmd/Ctrl+1` to `9`, which keep their tab meaning. Swiping between Spaces tracks the pointer 1:1. When the Spaces do not fit beside the foot buttons they move to one line of their own above them, never to a second one. When that line is full it scrolls sideways, with a finger, the wheel or the arrow keys. The current Space holds on to the edge it would leave, so it is always in view, and Show all Spaces at the end of the line opens a menu with every icon and name. A Space without an icon shows the first letters of its first two words. Icons and letters are always whole characters.
- The address and the foot stay in place. Everything between them scrolls. Tabs fade out over 12px above New tab instead of ending in a cut line.
- **Two edges.** Every first icon (sidebar button, address, tab, New tab, agent, downloads) shares one center line, and so does every last icon. `--lead`, `--edge` and `--edge-sm` place them. Counts and text buttons end where those icons end.
- An empty Space says so once. New tab below it is the way to start, the page area names the shortcut in one line that is a button too, and Clear is hidden while there is nothing to clear.

### Tab rows and folders

- Tab rows: 32px tall, `--radius-md`, padding inline 8px, `--icon` favicon, title at `--type-base` on one line with an ellipsis. The full title is in the tooltip and the accessible name.
- A built-in page shows its own icon in the row and in the address. A site without a favicon shows its first letter.
- Selected tab: persistent `--control-hover` fill and `aria-selected="true"`. Selection is instant.
- The close button (24px, `aria-label="Close tab"`) is always in the DOM, shown on hover, focus and selection, always shown under `pointer: coarse`, and is also in the context menu.
- Audio, agent and sleeping state each have an icon plus accessible text, never color alone. Pinned tabs are favicon tiles in an even grid.
- Folders use `role="tree"`. A disclosure chevron turns without animation, children indent 16px, the folder opens with a measured height. Folder names are nouns the user chose.

### URL pill and toolbar

- 32px tall, `--radius-full`, `--control` fill, `--type-base` sans. At rest it shows the host; on focus it shows the full URL and selects it. Security state uses an icon plus words when the connection is not secure. Never color alone. Escape first reverts an edit, then returns focus to the page.
- Page load progress is a 2px `--accent` bar along the pill's bottom edge driven by `transform: scaleX()`, fading out over 150ms when done.
- Toolbar: at most three groups: navigation on the leading edge, URL pill in the middle, actions on the trailing edge with at most one primary action. Height 40px, `gap: var(--space-2)`, groups `margin-inline: var(--space-3)`.
- It never wraps and never scrolls. When width runs out, the lowest priority actions fold into one More menu.

### Peek and split view

- Peek opens a link in a centered panel over the current tab: `width: min(960px, 100vw - 64px)`, `height: calc(100vh - 96px)`, `--radius-xl`, `--shadow-lg`, `--backdrop` behind it. Its header has the host, Open in new tab, Open in split view and Close. Escape or a backdrop click closes it and returns focus to the link.
- Split view places two to four pages in cards with an 8px gap between them, in the same frame as a single page. The focused pane has a 2px `--accent` outline; the others stay at full contrast.
- The page stays in view, dimmed by `--backdrop`, under a peek and the command bar. A menu does not dim it.
- The agent bar and the find bar share one lane above the page. When both do not fit, the lane takes two rows, and View steps folds away first.

### Page frame

- The page is a card with a 10px radius, set 8px in from every free edge of the window. The edge shows the Space tint, the same as the sidebar, so the page is the only bright surface.
- `appearance.page_frame` turns the frame off, and the page then fills the window. Windows keeps square corners.
- On macOS the window buttons sit on the sidebar, whichever side it is on, and hide with it. They never cover the page.

### Find bar

- Attaches to the top trailing corner of the page area, opens instantly from `Cmd/Ctrl+F` with focus in the field and the current selection as the query.
- It sits in the lane without a border or shadow of its own, and Close is its only cross.
- Field, a count in tabular figures (`3 of 12`), Previous, Next and Close. No match reads `No matches` in `--text-secondary`, not red. Enter goes to the next match, Shift+Enter to the previous. Escape closes and returns focus to the page.

### Toasts

- Bottom center of the page area, `max-width: 360px`, `--surface-raised`, `--radius-lg`, `--shadow-lg`. One line of status and at most one action.
- `role="status"` for success and info, `role="alert"` for errors. Text wraps and never truncates.
- A download that ends says so in one toast, unless the downloads list is open or an agent asked for the file. Its action is Open, its context menu adds Show in folder, and Focus sidebar goes to Open first. It leaves after 10 s, because the downloads list keeps both actions.
- Toasts without an action leave after 4 s, paused on hover and focus. Toasts with an action (Undo) stay until dismissed or replaced by the next action. The same undo is always available from the command bar and its shortcut. Stacked notices order error, warning, success, info.

### Permission and agent approval prompts

- **Permission prompts** anchor to the URL pill because they speak for the site. The origin is bold. Buttons are specific verbs: Allow camera, Block. Neither is autofocused; Escape dismisses for now and grants nothing. The prompt is scoped to its tab and never blocks the rest of the browser.
- **Agent approval prompts** state who is asking, the exact action and the target in plain words: `Fill 3 fields on example.com and submit`. A disclosure shows the raw command in mono. Buttons: Allow once, Allow on this site, Deny. Deny holds initial focus. A prompt never approves on a timer; if the request expires it changes to an expired state with no buttons that act.
- **Page dialogs** (alert, confirm, prompt, leaving a page) take the keyboard, because the page waits for them, and give it back once answered.
- A prompt from a page that is not the active tab appears with its page: under the header of a peek or a quick window, where the page moves down to make room, or over the top of a split pane.
- While the sidebar is hidden, as in a small window, every prompt stands above the page, which moves down to make room. The shortcut that moves the keyboard to the sidebar goes to the prompt first.
- In the sidebar the answers are 32px tall and fill each line of the card. Over a page they keep their own width at the trailing edge. When an agent offers several answers, none of them is primary.
- All use `--surface-raised`, `--radius-lg`, `--w-form` at most, and `role="alertdialog"` with a name and description.

### Agent activity indicators

- A tab an agent is driving shows a static agent icon in its row plus the accessible text `Agent working`.
- While an agent has control of the visible page, a bar at the top of the page area reads `Agent is using this tab` with Stop and View steps. Nothing glows, pulses or breathes.
- A spinner appears only while a step is running and stops when it ends. Agent actions use exactly the motion of the matching human action.

### Downloads panel

- A popover anchored to the downloads button, also a command. Rows 48px: file icon, name truncated in the middle so the extension stays visible, size and progress in tabular figures, a labeled `<progress>` while active.
- Row actions: Open, Show in folder, Cancel, Retry. They exist in the DOM and the context menu, not only on hover.
- The time left comes first, and a unit both sizes share is written once: `2 min left, 30.0 of 50.0 MB`. Times are rounded. Sizes keep three significant digits: `1.24 GB`. Empty: `No downloads yet`, `Files you download show up here.`, one action.

### Settings page

- One section at a time. A side list with an icon per section and a search field leads; under 720px it becomes a select. Inside a section, related rows sit in one card under a short group label, with the label and one-line description at the start and the control at the end.
- Search shows the best match first, across sections. A match in the label counts most, then the hidden search words, then the section, then the description. The search words hold the names other browsers use. When no setting has every word, the closest ones show and the count says so. Enter moves to the first result.
- `crates/ui/tests/js/settings-search.test.js` holds 40 things people look for. Each finds its setting first or second. A renamed or new setting keeps that true.
- A setting that is not at its default has an accent bar at the start of its row and a Reset button before its control. The room for Reset is always there, so nothing moves when it shows. Show changed settings, under the search, lists all of them.
- One place for each setting. A thing that has no setting but that people look for, such as text size, gets a row that says how it works.
- A setting that depends on another is inert until that one is on. A form to add an entry stays closed until asked for.
- Library uses the same layout.
- Changes apply immediately. No Save button. A change that cannot apply shows an inline error under its row.
- Destructive actions sit at the end of their section in the Danger role and confirm with a specific verb (`Clear data`). The clear browsing data dialog says in one sentence what goes and what stays, and what cannot be limited in time, before the button is pressed. Every setting is also a registry command, so it is reachable from the command bar and agents.

### Site header, docs layout and home page

- Header: sticky, `--header-h`, opaque `--bg` at rest, float material and a 1px bottom hairline once scrolled. It holds the logo, three to five links, search, the appearance control and one primary pill.
- Docs: navigation tree 260px, reading column, outline 220px at wide; tree and column at expanded; one column with a drawer under 1024px. The outline (`.toc`) marks the current section with `aria-current="location"` and hides first. The tree (`.sidebar`) becomes the drawer next.
- `<a class="skip" href="#main">Skip to content</a>` is the first focusable element. One h1, sequential headings, distinct `aria-label` on every `nav`. Every h2 to h4 has an id and a `.anchor` self-link that shows on hover and keyboard focus. Page end: Updated date, and a `.pager` with previous and next using `rel="prev"` and `rel="next"`.
- Home: a headline of two to five words, one supporting line at 1.25rem in `--text-secondary` within 40ch, and two actions: one primary pill and one text link. Imagery is real orbweave UI on flat `--surface` with `--radius-lg`, a hairline and `--shadow-lg`, with a light and a dark variant.

## Focus and keyboard

- `:focus-visible { outline: 2px solid var(--focus-ring); outline-offset: 2px; }`, following the element's radius, appearing instantly. Fields use `outline-offset: 0` plus `border-color: var(--focus-ring)`. `outline: none` without a replacement fails review.
- In lists (tab rows, command bar results, menus, tree) the whole row highlights instead of a ring.
- Tab order follows reading order. No positive `tabindex`. Composite widgets use roving focus: one Tab stop, arrows inside, Home and End to the ends. Opening a transient surface moves focus into it. Closing returns focus to what opened it. Focus never moves without a user action and never moves when content replaces a skeleton.
- What an agent or a page in the background does never takes the keyboard from a person who types in a page or in the address field. An agent cannot open the command bar, its peek is always the small card in the corner, and the sidebar or the downloads it shows leave the keyboard alone.
- A page gets Escape first, on every platform. Escape stops loading or closes the peek only when the page did not use it.
- One press does one thing. A handler that uses a key calls `preventDefault`, or the browser acts on the same press. While an input method composes text, the interface leaves every key alone.
- The Menu key and Shift+F10 open the menu of what has focus: a page menu opens at the link or field in use, and a page with its own menu gets the event first. Whatever a menu closes over gets focus back.
- What a pointer can drag, keys can move: Alt+Up and Alt+Down move a tab in the list or a Space in the switcher, menus offer the same, and the new position is announced once.
- Focus never lands behind a popover. The downloads close when focus goes to a control they cover.
- A button that asks for a second press takes the question back on Escape and keeps focus.
- A list that is not a native list tells its length and each item its position.
- The warning about a dangerous site starts on Go back. Escape goes back too. Open anyway takes a click or Space, never Enter.
- A site with a bad certificate shows a page of the browser with the address, what is wrong, Go back and Try again. It starts on Go back and offers no way to continue.
- Escape steps back one level: clear a field with text, then close the topmost layer. Outside click dismisses transient surfaces unless an operation in progress owns them. Dialogs with unsaved input ask before discarding.
- Platform and browser-standard shortcuts are never repurposed: address, new tab, close tab, reopen, find, reload, back, forward, zoom, tab 1 to 9. Custom shortcuts exist only for the most frequent orbweave commands. Shortcuts appear in menus, tooltips and command bar results in `<kbd>`, with macOS modifiers ordered ⌃ ⌥ ⇧ ⌘.
- Default shortcuts leave alone what editors on sites use (save, bold, italic, link and the like). On Windows and Linux none uses Ctrl with Alt, which types letters on many keyboards and switches workspaces on many desktops. Every key that works is listed in Settings, Shortcuts and can be changed there.
- Tab that leaves a page lands on the first control of the interface at once, and Shift+Tab that leaves the interface lands on the last control of the page. No press is lost between the two.
- On Linux a screen reader may start after the browser. The engine asks which events are wanted only when a page process starts, because its bus filter drops later news of it. orbweave therefore asks for focus, caret and selection events itself from the start. Changes of text and live regions stay off until a reader runs, since they double the work of a busy page: a reader that starts late gets them from pages opened after it, and from the interface after a restart of the browser.

## Motion

Every duration and curve comes from the shared tokens. A literal `cubic-bezier()` or millisecond value in component CSS fails review.

### Curves

| Token | Value | Use |
|---|---|---|
| `--ease-out` | cubic-bezier(0.23, 1, 0.32, 1) | Anything entering or leaving |
| `--ease-in-out` | cubic-bezier(0.645, 0.045, 0.355, 1) | Something on screen moving or morphing |
| `--ease-press` | cubic-bezier(0.25, 0.46, 0.45, 0.94) | Button press scale |
| `--ease-panel` | cubic-bezier(0.32, 0.72, 0, 1) | Sidebar and drawer opening |
| `--ease-resize` | cubic-bezier(0.25, 1, 0.5, 1) | Folder and accordion height |
| `--ease-reveal` | cubic-bezier(0.19, 1, 0.22, 1) | Home page intro and reveals only |

Ease-in is banned on all UI. Hover color and background change at once, without a transition. `linear` is allowed only for progress fills and spinners.

### Durations

```css
--dur-hover: 120ms;   --dur-press: 150ms;        --dur-fade: 150ms;   --dur-tooltip: 125ms;
--dur-popover: 180ms; --dur-popover-exit: 120ms; --dur-modal: 220ms;  --dur-modal-exit: 150ms;
--dur-toast: 250ms;   --dur-toast-exit: 200ms;   --dur-layout: 250ms; --dur-chrome: 300ms;
--dur-chrome-exit: 220ms; --dur-settle: 500ms;
```

Exits are shorter than entrances. Product UI stays under 300ms; the sidebar may reach 300ms. Nothing exceeds 500ms outside the home page.

### By surface kind

| Surface | Motion |
|---|---|
| Keyboard driven: command bar, search palette, find bar, list selection, tab cycling, Space switch by shortcut, focus | None. At most an opacity fade of 120ms with no transform. |
| Rows hovered constantly: tab rows, results, docs nav, outline links | Instant |
| Buttons | Hover color changes at once; press `scale(0.97)` over `--dur-press` `--ease-press` |
| Anchored overlays: menus, popovers, Space picker, downloads panel, permission prompt | Opacity 0 and `scale(0.96)` from the trigger corner, `--dur-popover` `--ease-out`; exit by opacity over `--dur-popover-exit` |
| Tooltips | First after 500ms hover (instant on focus), then neighbours with no delay. Opacity and `scale(0.97)`, `--dur-tooltip` |
| Dialogs, peek | Centered, opacity and `scale(0.96)`, `--dur-modal` `--ease-out`, backdrop on the same clock; exit fade `--dur-modal-exit` |
| Toasts | From `translateY(100%)` at their edge, `--dur-toast`; leave toward the same edge, `--dur-toast-exit` |
| Sidebar overlay | `translateX(-100%)` to 0, `--dur-chrome` `--ease-panel`; back over `--dur-chrome-exit` `--ease-out`. Never width or margin. |
| Folders, accordions, tab insert and close | Measured height over `--dur-layout` `--ease-resize`. A removed item leaves layout at once and fades over 120ms. |
| Dragging: tabs, split divider, sidebar edge | 1:1 with no transition while held; settles over 180ms `--ease-out` on release |
| Small swaps: copy to copied | Opacity and `scale(0.8)` to 1 over 100ms. Reload to stop swaps instantly. |
| Skeleton to content | Opacity cross fade only, `--dur-fade` `--ease-out` |
| Docs pages | No route transitions, no scroll reveals. Code tab indicator slides over 200ms `--ease-in-out`; the panel swaps instantly. |
| Home page | One intro, played once, at most four reveals out of the first view: opacity and `translateY(12px)` over 500ms `--ease-reveal`, each triggered once by an intersection observer |
| Bulk changes, session restore, agent batches | No per-item animation; the list updates once |

### Hard rules

- Animate `transform` and `opacity` only, plus small `clip-path` and `filter` values. Never animate width, height (except measured folders), top, left, margin, padding or box-shadow. Toggled UI uses transitions, which retarget, never `@keyframes`. Entrances use `@starting-style` or a `data-state` flip after mount.
- One entrance per container. No staggered rows inside product UI. No bounce or overshoot anywhere. Nothing starts from `scale(0)` or under 0.9.
- Never `transition: all`. Declare transitions on the base state. Nothing loops while idle. Spinners run only during real work and pause when the window is hidden or the element is off screen.
- `will-change` never lives in base CSS. Add it during an animation only after seeing dropped frames. `backdrop-filter` never animates.

### Reduced motion

Under `prefers-reduced-motion: reduce`, remove all movement: translate, scale (press scale included), height animation and slides. Keep opacity and color changes, which become a `--dur-fade` cross fade. Spinners stop on a static frame next to text. Smooth scrolling is enabled only under `no-preference`. Video and animated images never autoplay and always have a visible pause control. Never use a blanket rule that removes every transition.

## Empty, loading and error states

Every data region (tab list, history, downloads, command bar results, search palette results) ships four states, set by `data-state="empty|loading|content|error"`, each with a synthetic fixture that forces it.

### Empty

- Centered in its region: optional 32px icon in `--text-tertiary`, a title at `--type-md` weight 600, one sentence in `--text-secondary` within 36ch, one action. `display: grid; place-items: center; gap: var(--space-2); padding: var(--space-8)`.
- One message, never two stacked messages that say the same thing, never an alert. Never shown before the first load finishes. Counts stay hidden until real data arrives; no fake zero.
- Examples: `No tabs in this Space yet`, `Open a page to start.`, with the New tab row below the list as its one action. `No bookmarks yet`, `Pages you bookmark show up here.`, with Import bookmarks.

### Loading

- Read cached and local data synchronously so most views never load. Docs pages are complete static HTML.
- Under 250ms, show nothing new. The skeleton is in the layout from the first frame at `opacity: 0`, so neither it nor the content moves anything. Once visible, a skeleton stays at least 300ms.
- A skeleton is the real component rendered with placeholder data, not a hand-drawn shape. Titles, headers, toolbars, field labels and controls render real; only values that come with the data become placeholders.
- One placeholder tone: `color-mix(in oklab, currentColor 7%, transparent)` light, 9% dark, 14% under `prefers-contrast: more`. Text bars are glyph height inside the full line height, the last line ends at 60% width. Images keep their final size and radius.
- Shimmer, when used, is one band per region moving leading to trailing: 1 s sweep, 0.5 s rest. It stops under reduced motion, in hidden windows and after 10 s. No opacity pulsing.
- After 10 s, add one status line saying what is still happening, offer Cancel when safe, and switch to a determinate bar when progress is measurable. Spinners live only inside a working control. Content never loads behind a spinner or a `Loading…` string.
- The region is `aria-busy="true"` with a name (`Loading history`). The placeholder subtree is `aria-hidden="true"` and `inert`. If a load took over 1 s and focus is inside, one polite message announces the result.
- A refresh never returns to a skeleton: content stays, values update in place, and an indicator appears only after 180ms. Stale results dim to `opacity: 0.6` after 180ms until new ones land.
- The swap produces zero layout shift in the chrome and keeps cumulative layout shift under 0.1 on the site.

### Errors

- Next to the problem, replacing only the data region. Header, toolbar and sidebar stay.
- A warning that takes the whole page (dangerous site, certificate, stopped page, page that did not open) starts with a 48px tinted icon tile above its title.
- A page that did not open shows the address, one sentence with the cause (no internet, no such name, refused, too slow, blocked port, no secure connection), what to try, and Try again, which has the focus. The words and the code of the engine come last, in one small line.
- Say what happened, say how to fix it, never blame. Offer Retry that works in place.
- Fields: `aria-invalid="true"`, `aria-describedby` to the message, `--danger` with an icon. A failed form submit moves focus to the summary.
- A failed refresh keeps the content and shows a small inline notice with Retry. Success messages state what changed: `Bookmarks imported`, not `Successfully imported`.

## Icons

- One orbweave icon set, drawn for orbweave, served as one SVG sprite of `<symbol>` elements used through `<use>`. No icon fonts, no third-party packs, no emoji as icons. The logo lives apart from the sprite.
- Two cuts: 16px for dense rows (tab rows, menus, docs nav) and 20px for the toolbar and command bar, each drawn separately. Icons render only at those sizes, except that the 16px cut follows larger text up to 20px. Outline style, `stroke-width: 1.5` on both cuts, round caps and joins, straight edges on the pixel grid, about 1 unit of padding on the 16 cut and 2 on the 20 cut. One small corner radius rule for the whole set; pointed tips stay pointed.
- `stroke: currentColor` and one color. Depth comes only from a second layer at `opacity: 0.4`. Selection is shown by the control, not a different drawing.
- Decorative icons get `aria-hidden="true" focusable="false"`. Icon-only controls get an `aria-label` that starts with a verb and a matching tooltip with the shortcut.
- Tooltips use sentence case, start with a verb, stay under about 60 characters, end without a period, appear only on icon-only controls, sit 4px from the target and close on blur, pointer leave or Escape. Critical information never lives only in a tooltip.
- Review new icons at real size, at 1x and 2x, next to their siblings and their text, in light and dark.

## Writing

- Sentence case everywhere: buttons, menus, tabs, headings, tooltips, table headings. Buttons and links start with a verb and say what happens: Close 12 tabs, Open downloads folder. Confirmation buttons never say OK.
- Present tense, active voice, short sentences. No exclamation marks. No Latin abbreviations. No directional words such as above or left. Define a technical term on first use.
- Work in progress uses an -ing verb and an ellipsis (`Importing bookmarks…`). Finished work uses the past tense (`Bookmarks imported`).
- Counts are exact up to 999, then rounded: 1.2K, 12K. Sizes keep three significant digits. Times are rounded and never show 0 seconds.
- The ellipsis is `…` (U+2026). The em-dash character is never used anywhere; use a comma, a colon or a new sentence. Lint UI strings and docs for the em-dash, a trailing exclamation mark, Latin abbreviations, `click here` and Title Case button labels.

## Accessibility checklist

- [ ] Text meets 4.5:1 (large text 3:1), control boundaries and focus ring 3:1, in light, dark and increased contrast.
- [ ] Status, verdicts and selection never rely on color alone.
- [ ] Every control is one element with a role, a name and a working keyboard action. No click handlers on `div` or `span`.
- [ ] Focus is visible, follows reading order, enters transient surfaces and returns to the opener.
- [ ] Targets are at least 24 by 24 px; 44 by 44 px under coarse pointers, inside their container and without overlap.
- [ ] Reflows at 320px wide and survives 200% text zoom.
- [ ] Reduced motion removes movement but keeps fades. Reduced transparency makes float opaque. Forced colors keep focus and selection visible.
- [ ] Images have alt text or `aria-hidden`. Icon-only links and buttons have names.
- [ ] Landmarks are labelled, one h1, sequential headings, a skip link first. Loading regions are `aria-busy` with a name.
- [ ] Hover-revealed actions also appear on focus and exist in a context menu.
- [ ] An automated checker reports no violations.

## Verifying a screen

A screen is done only after this pass. Use synthetic fixtures and mocked services, never real history, bookmarks, profiles or accounts, and never a recording of a live screen. Write captures to a temporary folder outside the repository.

1. **Inventory.** List every surface and state the change touches, including every place that reuses a changed shared component.
2. **Capture** each surface at 640 and 1280 px wide, in light and dark, with the sidebar expanded and collapsed for chrome surfaces. Repeat at 320px for reflow.
3. **States.** Capture empty, loading (mock the response past 250ms), content and error, plus a refresh in progress where it applies.
4. **Look** at each capture: the surface name appears once; no two controls do the same job; spacing follows the scale and matches neighbours; nothing clips, overlaps or scrolls sideways at 640px (`scrollWidth <= clientWidth`); nothing stands alone on a row at 1280px; every action is reachable at 640px; hover fills appear on buttons and not on fields or toggles; icons come only from the orbweave set.
5. **Keyboard pass.** Reach and operate every control with the keyboard alone. Check focus visibility, order, Escape, and focus return.
6. **Contrast check.** Run the checker in light, dark and `prefers-contrast: more`, and once with `forced-colors: active`.
7. **Reduced motion.** Emulate `prefers-reduced-motion: reduce` and watch every touched animation: the fade still plays and no transform is left behind. Judge normal motion from a recording scrubbed at 10 to 25% speed with worst-case content, never from stills.
8. **Seam test** for loading: capture the skeleton frame and the content frame at the same size and diff them outside the placeholder areas. Any changed pixel there means something moved.
9. **Verdict.** Return approved or needs-fix. Each defect is one line: surface, width, appearance, issue, capture, smallest fix in a shared component. When a gap repeats across screens, fix the shared component once.

## Adopting the tokens in site.css

`--bg2` becomes `--surface`; `--bg3` and `--bg4` become `--surface-raised` or `--control`; `--line` and `--line2` become `--border-subtle` and `--border-control`; `--fg`, `--mut` and `--dim` become `--text`, `--text-secondary` and `--text-tertiary`; `--blue` becomes `--link`, `--focus-ring` or `--info` by role; `--green`, `--amber` and `--red` become `--ok`, `--warn` and `--danger`; `--sans` and `--mono` become `--font-sans` and `--font-mono`; `--top` becomes `--header-h`. `--purple`, `--pink` and `--grad` are retired. Raw radii, durations and breakpoints move to the scales in this document, and the looping `.pulse` animation becomes a static dot.

Component class names (`callout`, `cards`, `card`, `steps`, `table`, `badge`, `yes`, `no`, `part`, `kbd`, `eyebrow`, `lead`, `prose`, `anchor`, `toc`, `sidebar`, `pager`) stay as they are; only their values move to these tokens.
