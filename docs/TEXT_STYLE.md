# Procwell text style rules

Krishna set these rules for text on December 25, 2026. They apply to every word Procwell shows: the app's
labels, headings, table headers, guide and help text, and the user-facing documents (README, help guide and
changelog).

The mechanical parts are enforced by tools/lint_text.py, which runs in CI. The parts that need judgement
(main idea first, transition words, active voice, whitespace) are for authors and reviewers.

## The rules

Font:

- Use a clean, readable sans-serif font like Arial, Calibri or Helvetica
- Body text size should be 14-16px on desktop, 16-18px on mobile
- Avoid decorative, script or novelty fonts
- Allow user to adjust text size for accessibility

Formatting:

- Left-align paragraphs which is easiest to read
- Use 1.15 to 1.5 line spacing between lines of text
- Add a full blank line between paragraphs to distinguish them
- Indent the first line of each paragraph by 12-16px
- Bold important keywords and headers
- Use italics sparingly, only for emphasis
- Avoid underlining which can look like hyperlinks
- Don't use ALL CAPS which appears like shouting
- Limit font colors, using black or dark gray for most text

Paragraphs:

- Keep paragraphs to 3-5 sentences each, no more than 6
- Put the main idea of each paragraph in the first sentence
- Use transition words to connect paragraphs
- Break long paragraphs into shorter ones

Sentence Structure:

- Mix longer and shorter sentences for variety
- Prefer concise sentences under 25 words where possible
- Use active voice and strong verbs
- Avoid run-on sentences and excessive subordinate clauses

Lists:

- Use bullet points to break up long paragraphs or list items
- Capitalize the first word of each bullet point
- Punctuate bullets consistently - no punctuation, or periods on each
- Keep bullet points brief, no more than 2 lines each

Links:

- Differentiate links with colored, underlined text
- Use meaningful link text that describes the link target
- Avoid generic link text like "click here" or "read more"

Alignment:

- Align text to a grid to create visual balance
- For admin panels, use a labeled grid layout rather than centering
- Center-align headings selectively for impact

Whitespace:

- Surround text with generous margins and padding
- Increase line spacing for improved readability
- Add extra padding around headings, images and separators
- Let text breathe with ample whitespace

## How this applies to Procwell

- **Fonts.** Procwell bundles Inter (a clean sans-serif) for text and JetBrains Mono for code and paths.
  Segoe UI, the Windows system font, and egui's default sans-serif also count as clean sans-serif fonts.
  Decorative, script and novelty fonts are not used.
- **Body size.** Body text is 14.5 px, inside the 14-16 px desktop range. No text is smaller than 11 px or
  larger than 40 px.
- **Mobile.** Procwell is a Windows desktop app, so the 16-18 px mobile rule does not apply.
- **Adjustable text size.** The sidebar has a **Text size** choice under Appearance: Small (90%), Default
  (100%) or Large (125%). It uses egui zoom, is saved in text-size.txt, and Ctrl+plus, Ctrl+minus and Ctrl+0
  also zoom.
- **Capitals.** Sidebar group titles, table headers, section labels and status pills use sentence case or
  Title case, not ALL CAPS. For example, the sidebar says "Monitor" and "Manage", and table headers say
  "Name", "Version" and "Publisher". Acronyms such as CPU, RAM, PID, JSON and MCP stay in capitals. The list
  is in tools/lint_text_allow.txt and in tools/lint_text.py.
- **Admin panel layout.** Procwell is an admin-style tool, so labels and values sit in labelled grids and
  tables, left-aligned. Headings are centred only for impact, such as on a welcome screen.
- **Links.** Links use the accent colour. Underlining is kept for links only. Link text names the target,
  for example "Procwell help guide", never "click here" or "read more". The disclosure that used to say
  "Read more" now says "Show more details".
- **Paragraphs and sentences.** Guide, help and README text keeps paragraphs to 6 sentences or fewer and
  sentences to 40 words or fewer. Sentences over 25 words are flagged as warnings.
- **Bullets.** Bullets start with a capital letter, use one punctuation style per list, and stay within
  about 2 lines (160 characters).
- **Markdown documents.** Markdown has no first-line indent or line-spacing control, so the indent and
  line-spacing rules apply to rendered app text. Blank lines between paragraphs are kept.

## The lint

    python3 tools/lint_text.py            # errors fail, warnings are printed
    python3 tools/lint_text.py --strict   # warnings fail too
    python3 tools/lint_text.py --summary  # counts per rule
    python3 tools/lint_text.py --root DIR # lint another checkout, read-only
    python3 tools/test_lint_text.py       # unit tests

Output lines look like file:line:rule: severity: message.

| Rule | What it checks | Level |
| --- | --- | --- |
| all-caps | Words of 4 or more capital letters in user-facing strings and docs, unless allowlisted | Error |
| all-caps-transform | Displayed text turned into capitals with to_uppercase() | Error |
| link-text | Generic link text: click here, read more, here, this link, learn more | Error |
| sentence-length | Sentences over 25 words (warning) or over 40 words (error) | Warning / error |
| paragraph-length | Paragraphs over 6 sentences | Error |
| bullet-capital | Bullets that start with a lowercase letter | Error |
| bullet-punctuation | A list that mixes bullets ending with a period and bullets without | Warning |
| bullet-length | Bullets longer than 160 characters | Warning |
| underline | .underline() on text that is not a link, or <u> in docs | Error |
| italics | More than 3 uses of .italics() in one file | Warning |
| font-size | Body text outside 14-16 px, or any text outside 11-40 px | Error |
| font-family | Decorative, script or novelty font names | Error |
| text-size-adjustable | No set_zoom_factor or text_scale setting in src | Error |

A justified exception can be marked inline, with the reason:

    ui.label("FROM ./model"); // lint-text: allow all-caps -- Modelfile keyword
    <!-- lint-text: allow sentence-length -->

The marker applies to its own line and the next line. Use "all" to allow every rule on that line.
