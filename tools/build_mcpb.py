#!/usr/bin/env python3
"""Build the MCPB package (a zip) for Claude Desktop and the MCP Registry, and optionally the matching server.json.

  python3 tools/build_mcpb.py <windows-toolbox.exe> <out/process-manager-X.Y.Z.mcpb> [--server-json <out/server.json>]

- The package holds manifest.json, icon.png and server/process-manager.exe. It is read-only: no --allow-actions.
- The zip is deterministic (fixed time stamps, sorted names), so the same program gives the same SHA-256.
- The version comes from Cargo.toml; the manifest, server.json, the file name and the release URL are all checked against it.
- No key, certificate or other file is ever added: only the three entries above.
"""
import hashlib, json, re, struct, sys, zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPO = "https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager"
NAME = "io.github.KrishnaDistributedcomputing/process-manager"
SCHEMA = "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json"


def cargo_version() -> str:
    m = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)
    assert m, "no version in Cargo.toml"
    return m.group(1)


def sha256(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()


def main(argv: list[str]) -> int:
    args = [a for a in argv if not a.startswith("--")]
    sj = None
    if "--server-json" in argv:
        sj = Path(argv[argv.index("--server-json") + 1])
        args = [a for a in args if a != str(sj)]
    if len(args) != 2:
        print(__doc__)
        return 2
    exe, out = Path(args[0]), Path(args[1])
    version = cargo_version()
    if out.name != f"process-manager-{version}.mcpb":
        print(f"the file must be named process-manager-{version}.mcpb (the registry URL depends on it)")
        return 1
    data = exe.read_bytes()
    if len(data) < 1_000_000 or data[:2] != b"MZ":
        print("that does not look like the Windows program")
        return 1
    manifest = json.loads((ROOT / "mcpb" / "manifest.json").read_text(encoding="utf-8"))
    manifest["version"] = version
    entries = {
        "manifest.json": (json.dumps(manifest, indent=2) + "\n").encode("utf-8"),
        "icon.png": (ROOT / "vscode-extension" / "media" / "icon.png").read_bytes(),
        "server/process-manager.exe": data,
    }
    out.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for name in sorted(entries):
            zi = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            zi.compress_type = zipfile.ZIP_DEFLATED
            zi.external_attr = 0o644 << 16
            z.writestr(zi, entries[name])
    digest = sha256(out)
    print(f"{out} {out.stat().st_size} bytes sha256 {digest}")
    if sj:
        server = {
            "$schema": SCHEMA,
            "name": NAME,
            "title": "Process Manager",
            "description": manifest["description"],
            "repository": {"url": REPO, "source": "github"},
            "websiteUrl": REPO,
            "version": version,
            "packages": [
                {
                    "registryType": "mcpb",
                    "identifier": f"{REPO}/releases/download/v{version}/process-manager-{version}.mcpb",
                    "version": version,
                    "fileSha256": digest,
                    "transport": {"type": "stdio"},
                }
            ],
        }
        sj.parent.mkdir(parents=True, exist_ok=True)
        sj.write_text(json.dumps(server, indent=2) + "\n", encoding="utf-8")
        print("wrote", sj)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
