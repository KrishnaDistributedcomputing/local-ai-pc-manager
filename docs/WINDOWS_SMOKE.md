# Windows smoke checklist (v0.16.0 preview)

Owner-run verification on a real Windows 10/11 PC. Linux CI and `cargo-xwin` cannot close these items. Record build SHA, account type (standard / admin), and pass/fail with a short note.

Build under test: unsigned `procwell.exe` from the PR artifact (verify SHA-256 before running).

## Prep

1. Copy the unsigned exe to a working folder.
2. Confirm SHA-256 matches the PR note.
3. Start as a **standard user** first: `.\procwell.exe`
4. Optional: `.\procwell.exe --diag` and keep `startup.log` if anything fails.

## A. Process command line (local only)

| # | Steps | Expected |
| --- | --- | --- |
| A1 | Start two copies of the same program with different args, for example `powershell -NoProfile -Command "Start-Sleep 300"` and another with a unique marker in the arguments | Both appear under Processes |
| A2 | Select each process → details → Reveal command line | Markers differ; access-denied text for protected processes such as `csrss` |
| A3 | Processes → Export snapshot; open the JSON and Markdown | No command-line fields; markers absent |
| A4 | If MCP is configured, call `snapshot_processes` / process detail tools | Markers absent |
| A5 | Chat or Agents → Preview what will be sent (with a flagged-task fixture if you have one) | No raw task arguments |

## B. Disk usage Open in Explorer

| # | Steps | Expected |
| --- | --- | --- |
| B1 | Disk usage → scan your user folder → select a normal subfolder → Open in Explorer | Explorer opens that folder |
| B2 | In sunburst view, click the **second** large segment | Breadcrumb / selection matches that folder, not the first |
| B3 | Select an "N files" or "Other (N items)" row | Actions explain it is a summary; no recycle |

## C. Move to Recycle Bin (Preview)

| # | Steps | Expected |
| --- | --- | --- |
| C1 | Create a disposable folder with a unique name under your user profile; scan; select it; Move to Recycle Bin (Preview) | Confirmation shows the **exact** path |
| C2 | Confirm the move | Folder leaves the tree; appears in the Recycle Bin; can be restored from Explorer |
| C3 | Cancel a confirmation | Nothing moves |
| C4 | Point at a junction or link if you have one | Refused with a clear message |
| C5 | If available, try a network or removable path | Refused; original untouched |

## D. Nearby unaffected flows

| # | Steps | Expected |
| --- | --- | --- |
| D1 | Dashboard and Memory page still load | No crash |
| D2 | Trust check still lists unsigned items | Unchanged |
| D3 | End a non-critical test process with confirmation | Still works |

## Sign-off

- Build SHA:
- Windows edition / build:
- Account:
- Result: pass / fail
- Notes / screenshots:

Return this table to the engineering lead before the PR is marked ready for review merge.
