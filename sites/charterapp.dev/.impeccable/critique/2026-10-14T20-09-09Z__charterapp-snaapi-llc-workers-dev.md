---
target: "landing page (live https://charterapp.snaapi-llc.workers.dev/)"
total_score: 21
max_score: 32
na_heuristics: 7,10
p0_count: 1
p1_count: 2
timestamp: 2026-10-14T20-09-09Z
slug: charterapp-snaapi-llc-workers-dev
---
# Critique: Charter landing page (/)

Method: two independent reviews (A: design review, B: automated detector). The browser extension wasn't connected, so neither review could take screenshots or load the detector onto the page. Both worked from the live HTML, the source and the CSS. Contrast ratios are calculated from the token values.

## Design Health Score
| # | Heuristic | Score | Key issue |
|---|---|---|---|
| 1 | Visibility of system status | 2 | Nothing on the landing page says Charter isn't released yet. All 3 Download buttons point to a "not yet" page. |
| 2 | Match with the real world | 3 | The pillar ideas ("nothing generated", "same binary") never appear as headings |
| 3 | User control and freedom | 3 | The feature rail has no prev/next controls |
| 4 | Consistency and standards | 3 | The ghost button has no hover state. The CTA copy differs from the approved mockup. |
| 5 | Error prevention | 2 | "Download" promises something its target page can't deliver yet |
| 6 | Recognition over recall | 2 | 8 of 11 features are off-screen in the rail |
| 7 | Flexibility and efficiency | n/a | Single-scroll marketing page |
| 8 | Aesthetic and minimalist design | 3 | 11 equal-weight cards flatten the three pillars |
| 9 | Error recovery | 3 | /download/ offers next steps but no way to get notified |
| 10 | Help and documentation | n/a | Docs reviewed separately |
| Total | | 21/32 (66%) | Acceptable |

## Design Specificity Verdict
- The look is Charter's own: plum ground, single red glow, terminal hero, red status marks.
- The structure is the standard dev-tool template.
- charter.toml, the claim no competitor can copy, is never shown.
- Detector: overused-font ×2 (Geist and Geist Mono) is deliberate per DESIGN.md, so a false positive. extreme-negative-tracking on the hero h1 is a false positive on desktop; at 667px or narrower it sits exactly on the limit (-0.050em).
- The live page and the mockup gave identical detector results.
- No overlays: the browser extension wasn't connected.

## What's Working
- The terminal is the hero image. MCP is the only bright URL.
- Signal Red stays a signal and passes text contrast on the dark theme.
- The tagline carries all three pillars.

## Priority Issues
1. [P0] Download leads to a dead end. All Download buttons go to /download/, which says "will be published here with the first release" (download.rs:16). Fix: label the button honestly, or make /download/ useful (install steps with open questions marked, then charter dev). Commands: clarify, onboard.
2. [P1] The three pillars aren't the page's structure. Pillar 3 is split across cards 10 and 11. "Nothing generated" is absent from the page. Fix: add three evidence bands (MCP and REST returning the same record; a real charter.toml; the same binary in dev and prod), then rename the rail to "Everything else". Commands: layout, distill.
3. [P1] The 11-card rail is hard to discover and can't be used with a keyboard (styles.css:125). Fix: a grid from 900px up and a rail on mobile only, or add tabindex, an aria-label, an edge fade and controls. Command: adapt.
4. [P2] Light mode loses the terminal (white card) and fails contrast: red on white is 3.95:1, faint text is 3.29:1. Fix: keep the terminal dark in both themes, add a light-mode text red (about #C93A2E), darken --text-faint to about #6F6880. Command: colorize.
5. [P3] The closing CTA is generic and differs from the mockup ("Bring your own schema" vs "Try it on your own schema. / Single binary."). Command: clarify.

## Persona Red Flags
- Jordan: MCP is never shown working. Download gives "not yet".
- Riley: the same placeholder via 3 routes. "v0.1.0" in the terminal vs "First release coming soon" in the changelog. No hover on the ghost button. The rail can't be reached by keyboard.
- Casey (375px): terminal URLs are cut off. The 104px top padding pushes the terminal below the fold.
- Dana (backend dev comparing MCP runtimes): no MCP tool listing, no charter.toml, no "nothing generated".

## Minor Observations
- Dusk Gray on the terminal surface is 3.77:1 (t-dim fails AA).
- Focus styles exist only as a:focus-visible.
- The terminal pre has no screen-reader summary.
- Cards don't link to their docs pages.
- The ghost button border is 1.65:1.
- The wordmark is hidden at 480px and narrower (matches the spec).

## Questions to Consider
- Should Download be the primary action before binaries exist?
- Why does the visitor never see charter.toml?
- Can "same binary" be shown in one picture?
- What if 8 cards became one line?
