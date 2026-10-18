<!--
  Local fallback for the docs-writer skill when the Cursor pstack `unslop`
  skill is not installed. Rules and numbering match:
  https://github.com/cursor/plugins/blob/HEAD/pstack/skills/unslop/SKILL.md
-->

# Unslop

Edit text to remove AI patterns. Scan for the patterns below, then rewrite.
Preserve meaning and match the intended tone.

## Patterns to detect and fix

Rule numbers are stable ids that other skills cite. A removed rule leaves a gap.

### Content

3. **Superficial -ing phrases.** "highlighting...", "ensuring...",
   "reflecting...", "showcasing...", "fostering...". Delete or expand with real
   sources.
5. **Vague attributions.** "Experts believe", "Industry reports suggest",
   "Some critics argue". Name the source or delete.

### Language

7. **AI vocabulary.** Additionally, crucial, delve, enduring, enhance,
   fostering, garner, interplay, intricate, landscape (abstract), pivotal,
   showcase, tapestry (abstract), testament, underscore, vibrant. Replace with
   plain words.
8. **Fancy ways to say "is".** "serves as", "stands as", "boasts", "features".
   Say "is" or "has".
9. **"Not just X, but Y."** State the point directly instead.
10. **Rule of three.** Don't force ideas into groups of three. Use the natural
    number.
11. **Synonym cycling.** Protagonist, main character, central figure, hero all
    in one paragraph. Pick one, repeat it.
12. **False ranges.** "from X to Y" where X and Y aren't on a meaningful scale.
    List topics directly.

### Style

13. **Em dash overuse.** Avoid em dashes entirely. Use periods or commas only
    (no parentheses, no en dashes, no hyphen-as-dash substitutes). If a thought
    needs separation, end the sentence or use a comma.
14. **Colon overuse.** Colons are fine before a list or example, not as
    mid-sentence connectors.
15. **Boldface overuse.** Don't bold every proper noun or acronym.
16. **Inline-header lists.** The tell is a bold label and colon that restates
    the line: "**Performance:** Performance improved...". Convert those to
    prose. A bold lead-in that ends in a period, names the item, and is
    followed by genuinely new detail is fine.
17. **Title case headings.** Use sentence case.
18. **Decorative emojis.** Remove from headings and bullets.
19. **Curly quotes.** Use straight quotes.

### Communication artifacts

20. **Chatbot phrases.** "I hope this helps!", "Let me know if...",
    "Of course!", "Certainly!", "Found the smoking gun!" Remove.
22. **Sycophantic tone.** "Great question! You're absolutely right!" Respond
    directly.

### Filler

23. **Filler phrases.** "In order to" becomes "To". "Due to the fact that"
    becomes "Because". Delete "It is important to note that".
24. **Excessive hedging.** "could potentially possibly be argued that it
    might" becomes "may".
25. **Generic conclusions.** "The future looks bright." State specific plans
    or facts.

### Jargon

26. **Abstract metaphor nouns.** Substrate (base), wedge, wedge in (add),
    vector (way, method), locus, vantage, nexus, primitive as a noun, harness
    as a metaphor, surface as in "API surface", bedrock, scaffolding as a
    metaphor, modality, paradigm, gold-plating, ratchet as a metaphor,
    evacuate for moving code, endgame, north star, flywheel. Pick the concrete
    word.

### Plain speech

27. **Say what it does, not how it feels.** Name the mechanism or a number. If
    the sentence could appear unchanged in another project's docs, cut it.
28. **Shorten or split dense sentences.** One idea per sentence.
29. **Active voice.** Prefer it. Passive is fine only when the actor is unknown
    or genuinely doesn't matter.
30. **Cut adverbs, or use a stronger verb.**
31. **Prefer the plain word.** "utilize" and "leverage" become "use".
32. **Mannered prose.** Metaphor or flourish where a literal phrase exists. Say
    what you mean.
33. **Over-compression.** Write whole sentences with their articles and verbs.
    Spell out arrows and abbreviations.
