# What Disk Timeline can learn from Notch Pocket

Reviewed 2026-12-29: <https://www.notchpocket.com/>, version 1.0.7.

**In short:** Notch Pocket's strength is not its 15 tools. It answers one question per screen in a second, stays visible when closed, and lets you point at any chart to get the detail. Disk Timeline already has the clear headline number. It lacks the always-visible part, the pointing part, search, undo and a first-run guide.

## How this was done

- Every address in the sitemap (43), plus the home page, `llms.txt`, `pricing.md` and the web manifest, was downloaded.
- The home page, changelog, `llms.txt`, one comparison and four video pages were read in detail. The other pages were skimmed by outline or summary.
- All 21 videos were viewed as 12 evenly spaced frames each. Short animations between frames can be missed, and the sound was not listened to.
- The app was not installed. Anything about its behaviour comes from its videos and its own text. Onboarding and Settings are described there but not shown.
- "Rune can do it" below means the function exists in the pinned Rune commit. None of it has been tried in this app.

## The site

| Route | Purpose | Pattern worth noting |
|---|---|---|
| `/` | Hero, 15-tool tour, "works when closed", features, price, FAQ, closing call | One idea per section. The tour list switches the video beside it |
| `/videos` + 18 pages | One page per feature | Video, what it shows, short FAQ, related pages, download button |
| `/compare` + 5 pages | Against named rivals | "Facts checked" date, "Not listed" instead of "No", reasons to pick the rival, sources |
| `/blog` + 15 posts | Search questions people really type | Answer in the first sentence, says who makes the product, sources, FAQ |
| `/changelog` | 8 releases in two months | Dated, tagged Feature / Improvement / Fix, written as what changed for the user |
| `/buy`, `/thanks` | Checkout redirect and licence key | Hidden from search engines |
| `/llms.txt`, `/pricing.md` | Plain text for AI assistants | Whole product on one page |

There is no page at `/privacy`, `/terms`, `/support`, `/docs` or `/download`. Structured data covers the app, FAQ, videos and articles.

**Slips to avoid:** the site says both 14 and 15 tools, both a 7-day and a 10-day forecast, and two dates for release 1.0.7. Keep such facts in one place.

## The product

| Tool | What the videos show | Use for Disk Timeline |
|---|---|---|
| Stats | Tiles for CPU, memory, network; the chosen tile fills with colour and swaps the chart below. Hovering the chart shows value and time. Heat grid of peak hours. Disk tile turns red at 94% | **High** |
| Screen Time | Big number, stacked bars by category, average line, "32% vs prev week". Hover, click or pick a range, and both number and ranked list follow. "Clear" undoes the selection | **Very high**: same shape of problem |
| Claude usage | Four numbers with change arrows, 1D / 7D / 1M / 1Y, tooltip per bar, share bar by project, "..." menu with Copy Summary and Show in Finder | **High** |
| Files | Drop zone, row per file with progress, `9.8 MB → 1.6 MB`, green `-84%`, running "Saved 9.9 MB" | **High** for cleanup |
| Shelf | Drag in, right-click: Open, Open With, Show in Finder, Quick Look, Rename, Remove | **High** |
| Clipboard | Search field, type filters, hover-only actions, specific empty states | **High** |
| Home | Glanceable summary, `⌘K` search, Undo after completing a task, one friendly line of text | Medium |
| Timers | Several at once, visible beside the closed notch with a progress line | Medium: scan progress |
| Calendar | Week / Month switch, today marked | Low: already have a calendar |
| Notes, Weather, Units, Emoji, Message, Sounds | Unrelated to disks | None |

### Principles behind it

1. **One big answer first**, details below.
2. **Selection drives everything.** Point at a bar and the headline, chart and list all change together.
3. **Always say compared with what.**
4. **Still useful when closed.**
5. **Actions appear on hover, the full set on right-click**, so rows stay calm.
6. **Undo beats asking**, where an action can be undone.
7. **Empty states say what to do next.**
8. **Failures are explained.** Their changelog lists replacing a silent failure as a fix.

## Where Disk Timeline stands

| | Disk Timeline today | Notch Pocket |
|---|---|---|
| Headline answer | Strong: `+259 MB`, "mostly in Videos" | Strong |
| Personality | Strong: handwriting, pen strokes | Strong |
| Privacy story | Strong: local file, no network, open source | Good |
| Detail on hover in the chart | No | Yes |
| Trend against the previous period | No | Yes |
| Search | No | Yes |
| Right-click menu, Quick Look | No | Yes |
| Undo | No | Yes, for tasks |
| Visible when closed | Linux only | Yes |
| First-run guide | No, only "press Scan now" | Yes |
| Settings | No | Yes |
| Installer and updates | Build from source | Signed DMG, automatic updates |

## What to apply

Size: S is a small change, M touches several files, L is a feature of its own.

### 1. Do first

| # | Upgrade | From | Size | Notes |
|---|---|---|---|---|
| 1 | **Menu bar icon on macOS**: free space, last scan, Open, Scan now, percentage while scanning | Live activity | M | Rune has its own `Tray` with a macOS version, so `ksni` is not needed there |
| 2 | **Daily scan on macOS** with a LaunchAgent at low priority | - | M | Without it there is no history, and every other idea has little to show |
| 3 | **Hover the timeline bars** for date, total and change since the scan before | Stats, Claude | S | Bars are only clickable today |
| 4 | **Right-click a row**: Open, Show in Finder, Quick Look, Copy path, Move to Trash | Shelf | M | `Tx::popup_menu`, `Tx::quick_look_path` |
| 5 | **First-run guide**: what it does, allow disk access, first scan, turn on daily scans | Onboarding | M | Resume at the same step if closed. The access notice already exists |

### 2. Do next

| # | Upgrade | From | Size | Notes |
|---|---|---|---|---|
| 6 | **Undo after Move to Trash**, with "Freed 1.2 GB" | Home, Files | M | Linux can restore. macOS must record where the item went, which `/usr/bin/trash` may not report |
| 7 | **Session total: "Freed 4.3 GB"**. Say "in Trash" until it is emptied, because space returns only then | Files | S | |
| 8 | **Search folders** with `⌘F`, over every level of the latest scan | Clipboard | M | History already holds all folders |
| 9 | **Trend badge**: "2x your usual week" beside the headline | Screen Time | S | Hide it until there is enough history |
| 10 | **Folder history** with Day / Week / Month, hover and an average line | Screen Time | L | This is Phase 2 of `PLAN.md`. Build its interaction like this |
| 11 | **Drop a folder on the window** to watch it | Files | S | `El::on_drop_files` |

### 3. Later

| # | Upgrade | From | Size | Notes |
|---|---|---|---|---|
| 12 | **Categories**: developer files, media, apps, caches, other, with a stacked bar that filters the list | Screen Time | L | Extends "File types" in Phase 4 |
| 13 | **Growth calendar**: a heat grid of which days grew most | Stats | M | Daily detail exists for 30 days only |
| 14 | **Settings**: alert limits, ignored folders, schedule, light mode | Settings | M | Limits and ignore rules are in Phase 3. The app has only a dark theme |
| 15 | **Copy summary** as text for a chat or ticket | Claude | S | Cheap companion to Export in Phase 3 |
| 16 | **Keyboard**: arrows, Enter, Space for Quick Look, `⌘R` to scan | Home | M | |
| 17 | **Signed app download and updates** | Installer | L | Needs a paid Apple developer account. Also stops the permission reset after each build |

### Do not copy

- **A notch panel.** Disks change over days. A menu bar icon does the job without a window that opens by accident.
- **Unrelated tools.** Their tool switcher exists because they have 15. One question answered well is the better position here.
- **The 8-minute trial and "14 sold" counter.** They do not fit a free, open-source app.
- **Mood lines** such as a thought for the day. They would dilute a tool people open when worried about space.

## Better workflow

```mermaid
flowchart LR
    A[First run: access + daily scan] --> B[Menu bar shows free space]
    B -->|alert or click| C[Headline: how much, compared with what]
    C -->|hover or pick a day| D[Same page follows the selection]
    D -->|search or drill in| E[Culprit folder]
    E -->|right-click, Quick Look| F[Move to Trash + Undo]
    F --> G[Freed so far]
    G --> B
```

Today it runs: open app, press Scan now, come back another day, press it again, read the list. The first and last steps are the weak ones.

## Website upgrades

`site/index.html` already has a clear promise and a good tour.

1. **It says "Linux only for now".** Add macOS to the hero, install steps and FAQ once this port is released.
2. **Record one 20 to 30 second video**: disk is full, open, see the culprit, clean up. Then one short clip per view. Muted, with a sound button and a still for people who prefer less motion.
3. **Add a changelog page**, written as what changed for the user.
4. **Write 3 or 4 honest pages** for real searches, such as "what is taking up space on my Mac", "System Data is huge" or a comparison with DaisyDisk, GrandPerspective and ncdu. Date the facts and say when the other tool is the better pick.
5. **Add FAQ structured data and `llms.txt`.** Both are quick.
6. **Keep your own look.** The page already shares a lot with theirs: hand-drawn notes around a centred headline, one coloured word, the "See it in action" button and a section about working when closed. Lean on what is yours, such as the orange number, the pen underline and the ten disk squares.

## Suggested order

1. Items 1 and 2: the Mac version starts collecting history.
2. Items 3, 4 and 5: quick to notice, and they make the first day clear.
3. Phase 0 and 1 of `PLAN.md` as written. File data is never collected for past scans, so do not leave it late.
4. Items 6 to 11, with 10 as Phase 2.
5. The rest, as wanted.
