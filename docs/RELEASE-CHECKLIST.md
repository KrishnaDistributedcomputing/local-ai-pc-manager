# Release checklist and incident steps

Short checklist for publishing a release of Process Manager (the program, the VS Code extension and the MCP package). The longer maintainer notes are in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md); the extension upload steps are in [PUBLISHING-VSCODE.md](PUBLISHING-VSCODE.md).

## Before and during a release

1. **Build and hash.** Build the Windows program, sign it with the maintainer's own certificate, and package the `.vsix` and `.mcpb` from that signed program. Write the SHA-256 of every file to `SHA256SUMS-vX.Y.Z.txt` (`sha256sum` on Linux, `Get-FileHash` on Windows).
2. **Compare the SHA-256 before uploading.** Hash each file again just before the upload, and on the machine you upload from, and check it against `SHA256SUMS-vX.Y.Z.txt`. If a hash differs, stop and rebuild; do not upload.
3. **Upload only signed assets.** The release assets people download must be the signed files made on the maintainer's machine. Files built by GitHub Actions are unsigned.
4. **Never re-run `release.yml` on an existing tag.** Creating the tag starts `.github/workflows/release.yml`, and its release step **overwrites assets with the same name** with unsigned CI builds. If the tag is created by a release that already has the signed files, cancel that run, or do not let it finish. To add a file later, upload it by hand.
5. **After uploading**, download the assets back from the release page and compare their SHA-256 again.
6. **After publishing to the Marketplace or the MCP Registry**, open the listing and check that the **version** and the **date** are the ones you just published, and that the README, icon and links look right:
   - Marketplace: `https://marketplace.visualstudio.com/items?itemName=krishna-venkataraman.process-manager`
   - MCP Registry: the server `io.github.KrishnaDistributedcomputing/process-manager`
   - GitHub Releases: `https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases`
7. Keep the signing key off the repository, the release files and the PC's normal folders. Back it up to a USB stick kept separately.

## If something looks wrong (a bad or unexpected version, an account problem)

1. **Recover the account.** Change the GitHub and Microsoft account passwords, check the signed-in sessions and revoke unknown ones, make sure two-factor authentication is on, and revoke tokens and authorized apps you do not recognise.
2. **Unpublish bad versions.**
   - Marketplace: on the publisher page, open the extension's **...** menu and choose **Unpublish** (or delete the bad version). Prefer unpublishing over removing.
   - GitHub Release: delete or replace the bad assets, or mark the release as a draft so it is hidden.
   - MCP Registry: set the bad version's status (for example deprecated) with `mcp-publisher status`, if the tool offers it.
3. **Report to Microsoft** (Marketplace) through the Marketplace support or report options, and to GitHub Support for the repository or account.
4. **Warn users** in the README and in the release notes: which versions are affected, what happened, and which version or file to use instead, with its SHA-256.
5. Find out how it happened before publishing again, and rotate anything that may have leaked.
