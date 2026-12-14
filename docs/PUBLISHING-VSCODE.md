# Publishing Process Manager for VS Code

How the **Process Manager** extension (`vscode-extension/`) is packaged and published to the Visual Studio Marketplace, how to update it, and what to do when something goes wrong. It follows the same conventions as the Snipwell extension (`krishna-venkataraman.snipwell`): same publisher, web upload first, no personal access token.

**State when this was written (14 December 2026):**

- The Marketplace publisher **Krishna Venkataraman** (ID `krishna-venkataraman`) exists: [publisher page](https://marketplace.visualstudio.com/manage/publishers/krishna-venkataraman). It was created in the browser with Krishna's Microsoft account. Microsoft retired global Azure DevOps personal access tokens on 1 December 2026, so this guide uses the web upload, and Trusted Publishing for automation.
- The extension is **not published yet**. The files are built (see below). The README images load from `raw.githubusercontent.com`, so they only show after `vscode-extension/media/` is on the `main` branch.
- Extension ID once published: `krishna-venkataraman.process-manager`. Marketplace page: `https://marketplace.visualstudio.com/items?itemName=krishna-venkataraman.process-manager`.

## What the package is

| File | What it is |
| --- | --- |
| `process-manager-<version>-win32-x64.vsix` | The Windows package. It carries the signed program as `bin/process-manager.exe` (about 22 MB). This is the one to publish. |
| `process-manager-<version>.vsix` | A universal package without the program (about 1.3 MB). Optional fallback: it shows a "not found" message and a download link until the app is installed. |

The extension works on Windows only. Publishing the `win32-x64` package means the Marketplace offers it only to Windows x64 users.

Checks the packaging script (`vscode-extension/scripts/package.mjs`) makes for you, because the Marketplace enforces them: `publisher`, `license`, `icon` (PNG, not SVG), `repository`, `bugs`, `homepage`, `categories` and `keywords` (at most 30) are set; README and CHANGELOG contain no SVG or http images and every relative image exists; no key, certificate or token files are inside; README images are rewritten to https addresses with `--baseImagesUrl`.

## 1. Package

**Do** (in `vscode-extension/`; the signed program comes from your release build):

```powershell
npm ci
npm run typecheck; npm run lint; npm test
node scripts/stage-exe.mjs ..\path\to\process-manager-0.10.0-win32-x64.exe
npm run package:win -- --out ..\dist
```

**Why each part:** `npm ci` installs the locked dependencies; the three checks must pass before you package; `stage-exe` copies the signed program into `bin/` (it refuses a file that is not a Windows program); `package:win` runs `vsce package --target win32-x64 --no-dependencies` with `--baseImagesUrl https://raw.githubusercontent.com/KrishnaDistributedcomputing/local-ai-pc-manager/main/vscode-extension/` and a matching `--baseContentUrl`, and prints the SHA-256.

**Why `publisher` must be `krishna-venkataraman`:** the Marketplace identifies an extension as `<publisher>.<name>`, and `publisher` must be the publisher **ID**, not the display name. A mismatch is rejected at upload.

**See:** `process-manager-0.10.0-win32-x64.vsix` and its SHA-256 on the last line. Check it with `Get-FileHash <file> -Algorithm SHA256`.

**Before uploading:** push to GitHub, then open `https://raw.githubusercontent.com/KrishnaDistributedcomputing/local-ai-pc-manager/main/vscode-extension/media/dashboard.png` in a browser and check the picture loads.

## 2. First upload (web, no token)

1. Open <https://marketplace.visualstudio.com/manage/publishers/krishna-venkataraman> and sign in with the Microsoft account that owns the publisher.
2. Choose **+ New extension**, then **Visual Studio Code**.
3. Drag `process-manager-0.10.0-win32-x64.vsix` into the box (or click to choose it) and choose **Upload**.
4. Wait for verification (usually a few minutes; refresh the page). The Marketplace checks the package, including a malware scan of the bundled program.
5. Open the public page and check the README, images, icon, categories and the "Windows" platform label.

**Why a web upload first:** it needs no token, and it is the same route as Snipwell.

**If the scan rejects the bundled program:** a program not signed by a public certificate authority can be flagged. Publish the universal `process-manager-0.10.0.vsix` instead (no program inside; the extension then points users to the GitHub release), and keep the `win32-x64` file as a GitHub Release asset.

## 3. Update later

Raise the version in `vscode-extension/package.json`, `Cargo.toml` (they must match; `tools/check_registry_files.py` checks), `mcpb/manifest.json` and `server.json`; add CHANGELOG entries; package again; on the publisher page open the extension's **...** menu, choose **Update** and upload the new file. The Marketplace refuses a version number that already exists.

## 4. Automatic publishing with Trusted Publishing (optional)

The release workflow (`.github/workflows/release.yml`) has a job that runs **`vsce publish --oidc`**. There is no token anywhere: GitHub gives the job a short-lived identity token, and the Marketplace exchanges it for a publish credential if the publisher trusts this repository and workflow.

**One-time setup (by Krishna, in the browser):**

1. On the publisher page (<https://marketplace.visualstudio.com/manage/publishers/krishna-venkataraman>) set up **trusted publishing** for the publisher and allow the GitHub repository `KrishnaDistributedcomputing/local-ai-pc-manager` and the workflow file `release.yml`. I could not check the exact screen: Microsoft's current publishing documentation describes where the setting is, and the names can differ from this guide.
2. In the repository, open **Settings > Secrets and variables > Actions > Variables** and add a variable `PUBLISH_VSCE_OIDC` with value `true`.
3. Push a tag: `git tag v0.10.0; git push origin v0.10.0`. The workflow builds, attaches the files to a GitHub Release and, because the variable is `true`, runs the publish job.

**What to know:**

- The workflow builds the program unsigned. The Marketplace package it publishes therefore carries an **unsigned** program. If you want the signed program inside, publish by web upload (section 2) first; the workflow's `--skip-duplicate` then does nothing for that version.
- The job has `permissions: id-token: write` and nothing else sensitive. Without the variable the job is skipped.
- If OIDC is rejected, the job log says which step failed (the OIDC token request, or the Marketplace exchange).

## 5. Optional: Open VSX (Cursor, VSCodium)

Create the namespace `krishna-venkataraman` at <https://open-vsx.org> (sign in with GitHub, sign the publisher agreement, create an access token). Then `npx ovsx publish process-manager-0.10.0-win32-x64.vsix -p <token>`. Type the token only at the prompt; never put it in a file, a commit or a chat. (The release workflow does not publish to Open VSX.)

## 6. Unpublish or remove

On the publisher page, the extension's **...** menu: **Unpublish** takes it off the Marketplace and keeps statistics (prefer this); **Remove** deletes it permanently and reserves the name; **Delete this version** (extension reports, Manage tab) removes one older version, and the number cannot be reused.

## 7. Troubleshooting

| Problem | Cause | What to do |
| --- | --- | --- |
| Rejected because of the publisher | `publisher` is not `krishna-venkataraman`, or you are signed in with another account | Fix `package.json`, package again, sign in with the owner account. |
| Image or SVG errors | vsce refuses SVG images and non-https images in README and CHANGELOG | Use PNG (the icon is `media/icon.png`). `npm run package` already fails early on this. |
| Images broken on the page | `vscode-extension/media/` is not on `main` yet | Push, then open a raw image address in a browser. |
| "already exists" | The version was uploaded before | Raise the version. |
| Name already in use | Another publisher uses the extension name | Rename `name` and `displayName`. |
| OIDC publish fails | Publisher does not trust the repository or workflow, or the job lacks `id-token: write` | Redo the one-time setup in section 4. |
| The package is about 10 MB | The program is inside (`win32-x64` package) | Expected. |

## Related

- [MCP guide](MCP.md)
- [Release checklist and incident steps](RELEASE-CHECKLIST.md)
- [Extension README](../vscode-extension/README.md)
- Microsoft: [Publishing Extensions](https://code.visualstudio.com/api/working-with-extensions/publishing-extension)
