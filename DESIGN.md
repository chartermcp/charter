---
name: Charter Console
description: Navy control plane with a teal accent and an amber bolt.
colors:
  teal: "oklch(0.704 0.14 182.5)"
  teal-ink: "oklch(0.277 0.046 192.5)"
  navy: "oklch(0.141 0.034 250)"
  rail: "oklch(0.12 0.03 250)"
  panel: "oklch(0.21 0.032 250)"
  paper: "oklch(0.985 0.003 250)"
  sheet: "oklch(0.995 0.002 250)"
  rail-light: "oklch(0.967 0.004 250)"
  ink: "oklch(0.985 0.003 250)"
  ink-deep: "oklch(0.21 0.032 250)"
  muted-dark: "oklch(0.705 0.014 250)"
  muted-light: "oklch(0.552 0.016 250)"
  line-dark: "oklch(0.274 0.028 250)"
  line-light: "oklch(0.871 0.008 250)"
  mark: "#f59e0b"
  destructive: "oklch(0.5 0.18 18)"
typography:
  headline:
    fontFamily: "Geist, sans-serif"
    fontSize: "1.75rem"
    fontWeight: 600
    lineHeight: "2rem"
    letterSpacing: "-0.025em"
  title:
    fontFamily: "Geist, sans-serif"
    fontSize: "1rem"
    fontWeight: 600
    lineHeight: "1"
  body:
    fontFamily: "Geist, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: "1.5rem"
  label:
    fontFamily: "Geist, sans-serif"
    fontSize: "11px"
    fontWeight: 600
    letterSpacing: "0.05em"
  mono:
    fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace"
    fontSize: "0.875rem"
rounded:
  sm: "6px"
  md: "8px"
spacing:
  page: "24px"
  card: "24px"
  stack: "24px"
components:
  button-primary:
    backgroundColor: "{colors.teal}"
    textColor: "{colors.teal-ink}"
    rounded: "{rounded.md}"
    padding: "0 16px"
    height: "36px"
  card:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.ink}"
    rounded: "{rounded.md}"
    padding: "24px"
  sidebar:
    backgroundColor: "{colors.rail}"
    textColor: "{colors.ink}"
    width: "16rem"
---

# Design System: Charter Console

## Overview

**Creative North Star: "Teal on navy"**

The console takes its color from snaapi.dev. Dark is a deep navy page, a darker rail, and cards one step lighter. Teal is the only action color: primary buttons, focus, the active sidebar bar, and the overview icon wells. Button labels are dark teal, the same pairing as the site. An amber bolt sits beside the product name. Everything else stays quiet so a person can scan records.

Light mode is cool paper with the same teal and the same dark label. Geist is the only UI face. There is no second display font, no gradient, no glow, and no noise.

**Key Characteristics:**

- Teal for actions, used rarely
- Deep navy and cool paper
- An amber bolt beside the name
- Hairline borders plus a short drop shadow
- Geist at a modest title size

## Colors

Dark carries the identity. Light repeats the same teal on cool paper. Destructive stays a deeper crimson so a delete button is not the teal button.

### Primary

- **Teal** (`oklch(0.704 0.14 182.5)`): primary buttons, focus rings, the active sidebar bar, and overview icon wells.
- **Teal ink** (`oklch(0.277 0.046 192.5)`): text on a teal button.
- **Amber** (`#f59e0b`): the bolt beside the product name.
- **Crimson** (`oklch(0.5 0.18 18)`): destructive actions, with white text.

### Neutral

- **Navy** (`oklch(0.141 0.034 250)`): the dark page.
- **Rail** (`oklch(0.12 0.03 250)`): the dark sidebar, a half-step under the page.
- **Panel** (`oklch(0.21 0.032 250)`): dark cards and popovers.
- **Paper** (`oklch(0.985 0.003 250)`): the light page, and text on dark surfaces.
- **Sheet** (`oklch(0.995 0.002 250)`): light cards.
- **Light rail** (`oklch(0.967 0.004 250)`): the light sidebar.
- **Deep ink** (`oklch(0.21 0.032 250)`): text on light surfaces.

### Named Rules

**The One Accent Rule.** Teal is for primary actions, focus, and the active nav mark. Do not paint cards, tables, or body text with it.

**The Separate Danger Rule.** Destructive actions use crimson, not teal.

## Typography

**Body Font:** Geist, sans-serif
**Label/Mono Font:** ui-monospace, SFMono-Regular, Menlo, monospace

Geist is variable, latin, served from `/console/assets/geist.woff2`.

### Hierarchy

- **Headline** (600, 1.75rem, 2rem, tight tracking): page titles.
- **Title** (600, 1rem): card headings.
- **Body** (400, 0.875rem, 1.5rem): descriptions and table text. Subtitles stop around 42rem wide.
- **Label** (600, 11px, wider tracking, uppercase): sidebar group names.
- **Mono**: identifiers, keys, and code.

### Named Rules

**The One Face Rule.** Do not add a display serif or a second sans for headings.

## Layout

The signed-in shell is a 16rem sidebar and an inset page. Content sits in a column at most 72rem wide, with 24px of page padding and 24px between sections. Below 48rem the sidebar stacks above the page instead of covering it.

## Elevation & Depth

Depth is a hybrid: the sidebar is darker than the page, cards are lighter than the page, and raised surfaces also carry a short two-layer shadow. The shadow is neutral black, not a glow.

### Shadow Vocabulary

- **Control** (`0 1px 2px oklch(0 0 0 / 32%)` in dark): buttons and icon wells at rest.
- **Surface** (`0 1px 2px oklch(0 0 0 / 28%), 0 10px 24px -10px oklch(0 0 0 / 45%)` in dark): cards, the inset page, and menus. Light uses the same shape with deep ink at a lower alpha.

Filled buttons rise 1px on hover and settle on press. That motion is off when the user prefers reduced motion.

## Shapes

Cards and standard buttons use an 8px radius. Compact buttons use 6px. The brand mark is an amber bolt. The active nav mark is a 2px-wide rounded bar on the left of the row.

## Components

- **Primary button:** teal fill, dark teal text, 36px tall, 8px radius. Hover lifts. Outline gains a shadow and does not move. Ghost stays flat.
- **Card:** panel fill, hairline border, surface shadow, 24px of vertical padding.
- **Sidebar:** darker navy rail. The active row uses a faint teal tint and a teal left bar. The product name is preceded by the amber bolt.
- **Overview step:** the icon sits in a 32px well tinted with teal at 10% opacity.

## Do's and Don'ts

- Do keep teal rare.
- Do keep destructive crimson distinct from teal.
- Do use Geist for interface text and a monospace face for identifiers.
- Don't add gradients, glow, grain, or a second display font.
- Don't restyle the docs site from these console tokens.
