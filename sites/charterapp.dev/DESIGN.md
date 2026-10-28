---
name: Charter
description: An API runtime built for MCP. One config file, one binary. Agents and people call the same API, over MCP or REST, with OpenAPI, docs and llms.txt generated for you.
colors:
  signal-red: "#E5483B"
  signal-red-deep: "#C93A2E"
  signal-glow: "rgba(229, 72, 59, 0.15)"
  signal-glow-soft: "rgba(229, 72, 59, 0.07)"
  signal-selection: "rgba(229, 72, 59, 0.32)"
  midnight-plum: "#0F0A16"
  plum-surface: "#1C1529"
  plum-line: "#2E243C"
  plum-line-strong: "#433556"
  bone-white: "#FAFAFA"
  pale-zinc: "#D4D4D8"
  fog-gray: "#A1A1AA"
  dusk-gray: "#82828C"
  terminal-green: "#4ADE80"
  terminal-fg: "#E4E4E7"
  ink-black: "#09090B"
  pure-white: "#FFFFFF"
  nav-hover: "rgba(255, 255, 255, 0.03)"
  nav-active: "rgba(255, 255, 255, 0.06)"
  lilac-mist: "#F6F2F9"
  lilac-line: "#E5DDED"
  lilac-line-strong: "#C9BED8"
  plum-ink: "#18121F"
  plum-ink-soft: "#3D3648"
  plum-ink-muted: "#57516A"
  plum-ink-faint: "#6F6880"
  forest-green: "#15803D"
  note-periwinkle: "#8FA2FF"
  note-periwinkle-deep: "#4C55C9"
  note-amber: "#F5A524"
  note-amber-deep: "#B45309"
  note-red: "#F0625A"
typography:
  display:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "clamp(42px, 6.2vw, 72px)"
    fontWeight: 600
    lineHeight: 1.03
    letterSpacing: "-0.03em"
  headline:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "clamp(36px, 5vw, 52px)"
    fontWeight: 600
    lineHeight: 1.05
    letterSpacing: "-1.6px"
  headline-cta:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "40px"
    fontWeight: 600
    lineHeight: 1.1
    letterSpacing: "-1.2px"
  section-title:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "clamp(28px, 3.2vw, 36px)"
    fontWeight: 600
    letterSpacing: "-0.8px"
  title:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "26px"
    fontWeight: 600
    lineHeight: 1.2
    letterSpacing: "-0.6px"
  lead:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "24px"
    fontWeight: 400
    lineHeight: 1.5
  body:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "18px"
    fontWeight: 400
    lineHeight: 1.55
  body-ui:
    fontFamily: "Geist, system-ui, sans-serif"
    fontSize: "16px"
    fontWeight: 500
  label:
    fontFamily: "Geist Mono, ui-monospace, monospace"
    fontSize: "13px"
    fontWeight: 400
  label-caps:
    fontFamily: "Geist Mono, ui-monospace, monospace"
    fontSize: "12px"
    fontWeight: 400
    letterSpacing: "0.6px"
  code:
    fontFamily: "Geist Mono, ui-monospace, monospace"
    fontSize: "14px"
    fontWeight: 400
    lineHeight: 1.85
rounded:
  xs: "6px"
  sm: "8px"
  md: "10px"
  lg: "12px"
  xl: "14px"
  full: "50%"
spacing:
  gutter: "24px"
  container: "1120px"
  gap-xs: "8px"
  gap-sm: "12px"
  gap-md: "16px"
  gap-lg: "24px"
  section-sm: "64px"
  section-md: "96px"
  section-lg: "136px"
components:
  button-primary:
    backgroundColor: "{colors.bone-white}"
    textColor: "{colors.ink-black}"
    typography: "{typography.body-ui}"
    rounded: "{rounded.md}"
    padding: "14px 22px"
  button-primary-hover:
    backgroundColor: "{colors.pure-white}"
    textColor: "{colors.ink-black}"
  button-ghost:
    textColor: "{colors.bone-white}"
    typography: "{typography.body-ui}"
    rounded: "{rounded.md}"
    padding: "14px 22px"
  button-small:
    rounded: "{rounded.sm}"
    padding: "10px 16px"
  feature-card:
    backgroundColor: "{colors.plum-surface}"
    rounded: "{rounded.xl}"
    padding: "28px 24px"
    width: "min(320px, 82%)"
  button-ghost-hover:
    backgroundColor: "{colors.nav-hover}"
    textColor: "{colors.bone-white}"
  terminal:
    backgroundColor: "{colors.plum-surface}"
    textColor: "{colors.terminal-fg}"
    typography: "{typography.code}"
    rounded: "{rounded.xl}"
    padding: "28px 28px 32px"
  docs-nav-item:
    textColor: "{colors.fog-gray}"
    rounded: "{rounded.sm}"
    padding: "6px 10px"
  docs-nav-item-hover:
    backgroundColor: "{colors.nav-hover}"
    textColor: "{colors.bone-white}"
  docs-nav-item-active:
    backgroundColor: "{colors.nav-active}"
    textColor: "{colors.bone-white}"
  standard-card:
    backgroundColor: "{colors.plum-surface}"
    rounded: "{rounded.lg}"
    padding: "20px"
  next-link:
    textColor: "{colors.bone-white}"
    rounded: "{rounded.lg}"
    padding: "20px 24px"
  docs-note:
    backgroundColor: "{colors.plum-surface}"
    textColor: "{colors.pale-zinc}"
    rounded: "{rounded.lg}"
    padding: "16px 20px"
---

# Design System: Charter

## Overview

**Creative North Star: "The Signal Lamp"**

Charter's site is a dark, warm room with one small light on. The ground is Midnight Plum, a near-black with a violet cast. In the top-left corner a single soft red glow warms it, like a lamp left on at a late working session. Everything else is quiet: hairline plum rules, muted gray prose, and Geist set tight and confident. Against that, Signal Red appears only in small marks: the terminal's status dot, the `$` prompt, the feature numerals, the docs eyebrow, the "next" arrow and the focus ring. These read as status lights, and they mean something because there are so few of them.

The mood is warm, nocturnal and focused. Pages are spacious and unhurried, with 96 to 136px between sections, one idea per band and plenty of dark around the important parts. A second, softer Signal Glow sits behind the first so surfaces read warmer against Midnight Plum. Signal Red still appears only as marks. The real product is the hero object. A terminal session running `charter dev` takes the place an illustration usually would, and in this system it is the main piece of imagery.

There is also a light theme, applied automatically through `prefers-color-scheme`. It inverts the room to Lilac Mist and Plum Ink and keeps the same structure and restraint. The terminal stays dark in both themes, because it is the hero image and a terminal is dark. Signal Red deepens slightly when it is used as text on light grounds.

**Key Characteristics:**
- A near-black violet ground warmed by a single radial red glow.
- Signal Red is used only as small signals (text, dots, numerals, rings), never as a field of color.
- The primary action is an inverted solid: the text color becomes the button.
- Depth comes from surface tone and 1px plum lines.
- Geist for words, Geist Mono for anything the machine says (labels, numerals, paths, terminal output).
- The real product (terminal output, config, brand mark) is the only imagery.

## Colors

A violet-tinted near-black with zinc grays for text and one hot red-orange signal.

### Primary
- **Signal Red** (`signal-red`): the system's single accent, used in the same value in both themes. It marks the terminal status dot, the `$` prompt, the feature card numerals (`01`–`07`), docs eyebrows, the labels on the standards cards, the next-page arrow and the 2px focus outline. It always appears as a small mark.
- **Signal Red Deep** (`signal-red-deep`): the light-theme text form of the accent (`--accent-text`). It is used for numerals, eyebrows, labels and arrows on light grounds, where full Signal Red only reaches 3.95:1. Dots, the prompt and the focus ring keep Signal Red.
- **Signal Selection** (`signal-selection`): text-selection highlight, Signal Red at 32% alpha (22% in light mode).
- **Signal Glow** (`signal-glow`): Signal Red at 15% alpha (12% in light mode), the primary radial wash on `body` (1200×620px at 12% / -8%, fading out by 72%).
- **Signal Glow Soft** (`signal-glow-soft`): a second, quieter wash (7% / 5% light) at the opposite corner. It adds warmth without turning the page into a purple gradient.

### Neutral (dark theme, default)
- **Midnight Plum** (`midnight-plum`): the page ground.
- **Plum Surface** (`plum-surface`): one step up (`#1C1529`). Used for the terminal, feature cards, standards cards, docs notes and the changelog empty state.
- **Plum Line** (`plum-line`): the default hairline. It goes on card and terminal borders, the header rule, the footer rule and the dividers between article sections.
- **Plum Line Strong** (`plum-line-strong`): a more emphatic hairline, used for ghost-button borders, the next-page link and the rail scrollbar thumb.
- **Bone White** (`bone-white`): headings, active navigation, the bright terminal text and the primary button fill.
- **Pale Zinc** (`pale-zinc`): docs lead paragraphs and note text, a little brighter than body text.
- **Fog Gray** (`fog-gray`): body prose, links at rest, card descriptions and the hero lead.
- **Dusk Gray** (`dusk-gray`): the faintest text, kept at or above 4.5:1 on both ground and surface. Used for the footer, docs nav group labels, the feature count, the "Next" kicker and dim terminal output.
- **Terminal Green** (`terminal-green`): only for the `✓` success ticks in terminal output.
- **Note colors** (`--info`, `--warning`, `--danger`): used only by docs notes. Note Periwinkle (`note-periwinkle`, light `note-periwinkle-deep`) is info, Note Amber (`note-amber`, light `note-amber-deep`) is warning, and danger is Note Red (`note-red`) in the dark theme and Signal Red Deep in the light one. Note Red is a lighter Signal Red so the label passes 4.5:1 on the tinted surface. Each passes 4.5:1 on its own note in both themes.
- **Ink Black** (`ink-black`): the text on the primary button.

### Neutral (light theme)
- **Lilac Mist** (`lilac-mist`) is the ground and **Pure White** (`pure-white`) is the surface.
- **Lilac Line** / **Lilac Line Strong** are the hairlines.
- **Plum Ink**, **Plum Ink Soft**, **Plum Ink Muted** and **Plum Ink Faint** map to text, soft, muted and faint.
- **Forest Green** (`forest-green`) is the light-theme `--ok`. The terminal keeps Terminal Green because it stays dark.
- Plum Ink Muted and Plum Ink Faint are tuned to 6.8:1 and 4.8:1 on Lilac Mist, so the gray steps stay distinct and both pass AA.
- The primary button inverts: a Plum Ink fill with Bone White text, darkening to Ink Black on hover.

### Named Rules
**The Signal Lamp Rule.** Signal Red is a status light, not paint. If you can see red from across the room, there is too much of it.

**The Readable Signal Rule.** When red carries text, it uses `--accent-text`, so it passes 4.5:1 in either theme. `--accent` is for non-text marks (dot, prompt, focus ring).

**The Token Rule.** Every color comes from the `:root` custom properties in `assets/styles.css`, and their names (`--bg`, `--surface`, `--line`, `--line-strong`, `--accent`, `--text*`) are kept as they are. A new color means a new token in both themes, never a one-off value.

## Typography

**Display Font:** Geist (with system-ui, sans-serif)
**Body Font:** Geist (with system-ui, sans-serif)
**Label/Mono Font:** Geist Mono (with ui-monospace, monospace)

**Character:** Geist does the talking: large weight-600 headlines with tight negative tracking, and plain 18px prose. Geist Mono marks anything that comes from the machine: numerals, eyebrows, paths, group labels, counts and terminal output. Both are self-hosted with `font-display: swap`.

### Hierarchy
- **Display** (600, `clamp(42px, 6.2vw, 72px)`, 1.03, -0.03em tracking, balanced wrapping): the landing hero headline only, capped at 900px wide. The tracking is in em units so it stays proportional at the 42px minimum.
- **Headline** (600, `clamp(36px, 5vw, 52px)`, 1.05, -1.6px): docs article titles. The closing CTA uses `clamp(36px, 4vw, 44px)` / -1.2px.
- **Section title** (600, `clamp(28px, 3.2vw, 36px)`, -0.8px): landing section heads and pillar claims.
- **Title** (600, 26px, 1.2, -0.6px): docs article `h2`s. Feature card titles are 18px at weight 500.
- **Lead** (400, 24px on the landing page, 22px in docs, 1.5): the paragraph that follows a headline, at most 580px wide on the landing page.
- **Body** (400, 18px, 1.55): docs prose in a 720px article column. Cards and the CTA use a tighter 18px / 1.3.
- **UI** (500, 16px): nav, buttons and the footer.
- **Label** (Geist Mono, 13px; 12px uppercase with 0.6px tracking for nav group labels): eyebrows, numerals, counts and kickers.
- **Code** (Geist Mono, 14px, 1.85): terminal output. The generous leading lets each line of output read as its own row.

### Named Rules
**The Machine Voice Rule.** Text the machine produces or numbers (paths, counts, numerals, eyebrows, terminal output) is set in Geist Mono. Everything people say is set in Geist.

## Layout

There is a single centered column with a 1120px maximum width and 24px side gutters on every page. Landing sections stack vertically with large breathing room: the hero starts 104px from the top (56px bottom so the terminal can sit higher), pillars and features close around 120–136px, and the CTA uses 112px top / 136px bottom. The landing hero copy stack (release pill, H1, lead, CTAs) is centered so it balances over the full-width terminal below; other landing bands and docs still align left. The closing CTA stays centered.

Docs use a two-part flex layout: a 220–260px sidebar nav and an article column of up to 720px, separated by a 56px gap. When space runs out, the layout wraps to a single column.

The features list changes form with the input. From 900px up it is a wrapping grid (`repeat(auto-fill, minmax(240px, 1fr))`), so every feature is visible at once. Below 900px it is a horizontal snap rail of `min(320px, 82%)` cards that scrolls inside its own box, fades over its last 28px to show there is more, and can take keyboard focus. The "→" in the feature count appears only in the rail form. At 640px and below, section padding tightens (hero 56px top, sections 88px bottom). The terminal widens 8px into the gutters and uses 11px mono with tighter padding so the `charter dev` banner (including the wrapped `curl` example) fits at 375px. At 375px wide the page itself never scrolls sideways (`overflow-x: clip` on `html` and `body`). Wide content such as the feature rail scrolls internally; the hero terminal is authored to avoid horizontal scroll at that width. Below 480px the wordmark is hidden and only the mark remains in the header.

## Elevation & Depth

The system is flat. No shadows appear anywhere. Depth comes from two tones, Midnight Plum for the ground and Plum Surface for objects, with a 1px Plum Line around each object. A stronger line (Plum Line Strong) marks things you can act on, such as ghost buttons and the next-page link. The only atmospheric depth is the pair of Signal Glow radials behind the hero: the main lamp and a quieter wash in the opposite corner. It never becomes a full purple gradient.

## Shapes

Corners are gently rounded on a small stepped scale. The larger the object, the rounder its corners:
- 14px for the terminal and feature cards.
- 12px for docs callouts, standards cards and the next-page link.
- 10px for buttons, 8px for small buttons and nav items.
- 6px for the focus ring.

The only full circle is the 10px terminal status dot. Borders are always 1px solid hairlines.

## Components

### Buttons
Buttons are solid or outlined, with no gradient, shadow or motion.
- **Shape:** gently rounded (10px). The small variant uses 8px.
- **Primary:** an inverted solid, with the theme's text color as the fill and Ink Black text. Padding is 14px × 22px, in Geist at 16px and weight 500.
- **Hover:** in dark mode the fill brightens to Pure White. In light mode it deepens to Ink Black.
- **Ghost:** a transparent fill with Bone White text and a 1px Plum Line Strong border, at the same size as the primary. On hover the border lightens to Dusk Gray and a 3% wash fills the button.
- **Focus:** a 2px Signal Red outline offset by 3px, with a 6px radius, on every focusable element (`:focus-visible`), not only links.
- Every Download button links to the one shared `DOWNLOAD_HREF`.

### Cards / Containers
- **Feature card:** Plum Surface with a 1px Plum Line border, 14px corners and 28×24px padding. It has a minimum height of 210px and a vertical stack with a 10px gap: a Signal Red mono numeral, then an 18px/500 title, then an 18px Fog Gray description.
- **Standards card (docs):** the same recipe on a smaller scale, with 12px corners, 20px padding and a Signal Red mono label. These sit in an auto-fit grid with columns of at least 200px.
- **Docs note:** a collapsible `<details>`, open unless the markdown asks otherwise. One note color drives everything: the surface is tinted with it (8% over Plum Surface, 6% in light), the border mixes 35% of it into Plum Line, and the 18px stroke icon and 12px uppercase mono label take it outright. Icons are a circled "i" for info, a triangle for warning and an octagon for danger, each with an exclamation or dot, drawn as CSS masks. The summary row is 14×20px with a Fog Gray chevron at the right, and the 16px Pale Zinc body indents to line up with the label. Draft pages open with a warning note. Notes are the one place a tone color fills an area, and only as a faint tint.
- **Empty state:** Plum Surface, 12px corners, a Plum Line border and Fog Gray text.

### Navigation
- **Header:** the brand mark (44px) with the 23px/600 wordmark on the left. Nav links on the right (Docs, Changelog, Download) are 16px, Fog Gray at rest and Bone White on hover or when they are the current page.
- **Docs sidebar:** groups have mono uppercase Dusk Gray labels. Items are 15px with 6×10px padding and 8px corners. Hover adds a 3% white wash and the active item a 6% white wash, with weight 500 and Bone White text.
- **Footer:** Dusk Gray text above a 1px top rule, with a 20px brand mark at 55% opacity.

### Terminal (signature component)
The hero object of the system: a real `charter dev` session, matching the CLI banner in `crates/cli` (surfaces, seeded admin block, example curl, startup logs). Marketing may use clearly fake placeholder secrets in the credential lines.
- The terminal has its own `--terminal-*` tokens, which are identical in both themes, so it stays dark on the light page.
- The frame is Plum Surface with a 1px Plum Line border, 14px corners and clipped overflow.
- The title bar holds a 10px Signal Red dot and a 12px mono Dusk/Fog path (`~/acme-api`), above a hairline rule.
- The body is Geist Mono at 13px / 1.7 with 24px padding (slightly tighter so the full banner fits). Within it, the `$` prompt is Signal Red, success ticks are Terminal Green, and the version plus MCP URL are Bone White at weight 500. Secondary URLs are Fog Gray and annotations / logs are Dusk Gray.
- Surface labels use an 8-character column (`REST`, `OpenAPI`, `Docs`, `LLMs`, `MCP`, `Worker`) as in the CLI.
- Below 340px it scrolls horizontally inside its own frame, which can take keyboard focus.

### Pillar (landing)
The three positioning claims each get a two-column band: the claim on the left (5fr) and the proof on the right (7fr), with a 56px gap and a 1px Plum Line between bands.
- **Copy:** a 32px/600 headline (-0.025em, balanced wrapping) over 18px Fog Gray body text capped at 44ch. Inline `code` is set in Geist Mono in Bone White. On desktop the copy column stays in view (`top: 32px`) while the proof scrolls past.
- **Proof panel:** uses the same `--terminal-*` tokens as the terminal, so it is dark in both themes. It has 14px corners, a 12px mono caption bar with no status dot (the dot belongs to the hero terminal), and 13px/1.7 mono content. Comments are dim, structural keys use the terminal foreground, and values are bright.
- **Environment comparison:** two side-by-side blocks on Plum Surface, each a mono definition list. The one value that differs between them is in `--accent-text`, which is Signal Red pointing at the only change.
- Below 860px each band stacks into one column. Below 640px the proof panels widen 8px into the gutters and drop to 12px type.

### Install-method tabs (docs)
Text tabs for Install script / Homebrew / Container on Install and Quickstart. Not pills: a flex row under a hairline, 16px/500 labels in Fog Gray, Bone White + weight 600 when selected, with a 2px Signal Red underline. Focus uses the global 2px Signal Red ring. Preference is stored in the `charter_install` cookie; SSR paints the matching panel, and a small vanilla script switches panels without hydration.

### Next-page link (docs)
A full-width outlined row: a 1px Plum Line Strong border, 12px corners and 20×24px padding. It holds a mono "Next" kicker, an 18px/500 title and a Signal Red arrow. On hover the border lightens to Dusk Gray.

### Pricing page (hidden)
`/pricing/` is a marketing page under `.pricing-page`: hero, two top-aligned plan cards, then the same closing CTA as the home page. Free is the narrower card. Pro is wider, with a Plum Line Strong border, and repeats Free’s features before its own. Each card puts the plan name above a large price word (Free or Contact), a full-width button, and a check list. No nav link; page meta sets `noindex, nofollow`. No list prices — Free / Contact only.

## Do's and Don'ts

### Do:
- **Do** treat `mockup/site/` as the visual source of truth. Match it before improving on it.
- **Do** draw every color from the `:root` tokens and define any new token in both the dark and light themes.
- **Do** keep Signal Red to small marks: text, numerals, dots, arrows and the focus ring. Use `--accent-text` when the red is text.
- **Do** use the inverted solid for the one primary action in a band, and the ghost button for the secondary one.
- **Do** set machine-produced text (paths, numerals, labels, terminal output) in Geist Mono.
- **Do** show the real product (terminal output, `charter.toml`, responses) where imagery is needed.
- **Do** keep pages free of sideways scrolling at 375px, and scroll wide content inside its own box.
- **Do** give every interactive element the 2px Signal Red focus outline.
- **Do** use the brand SVGs from `assets/brand/` as they are, choosing the on-dark or on-light mark through `prefers-color-scheme`.

### Don't:
- **Don't** use illustrations or stock art. The product and the brand mark are the only imagery.
- **Don't** introduce hard-coded colors outside the token set, or rename the existing tokens.
- **Don't** alter, recolor or redraw the brand marks.
