#!/usr/bin/env python3
"""Offline checks of server.json (MCP Registry) and the MCPB manifest against the rules the registry enforces.

  python3 tools/check_registry_files.py [server.json]      (default: server.json in the repository root)
  python3 tools/check_registry_files.py server.json --schema server.schema.json   (also validates with jsonschema)
"""
import json, re, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
errors: list[str] = []


def check(cond: bool, msg: str) -> None:
    if not cond:
        errors.append(msg)


argv = sys.argv[1:]
schema_path = None
if "--schema" in argv:
    i = argv.index("--schema")
    schema_path = Path(argv[i + 1])
    del argv[i : i + 2]
sj_path = Path(argv[0]) if argv else ROOT / "server.json"

cargo = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M).group(1)
ext = json.loads((ROOT / "vscode-extension" / "package.json").read_text(encoding="utf-8"))
man = json.loads((ROOT / "mcpb" / "manifest.json").read_text(encoding="utf-8"))
srv = json.loads(sj_path.read_text(encoding="utf-8"))

check(ext["version"] == cargo, f"extension version {ext['version']} != Cargo.toml {cargo}")
check(man["version"] == cargo, f"mcpb manifest version {man['version']} != Cargo.toml {cargo}")
check(srv.get("version") == cargo, f"server.json version {srv.get('version')} != Cargo.toml {cargo}")
check(re.fullmatch(r"[a-zA-Z0-9.-]+/[a-zA-Z0-9._-]+", srv.get("name", "")) is not None, "server name format")
check(srv.get("name", "").startswith("io.github.KrishnaDistributedcomputing/"), "name must start with io.github.<github-user>/ (case as on GitHub)")
check(0 < len(srv.get("description", "")) <= 100, f"description must be 1..100 characters, is {len(srv.get('description', ''))}")
check(len(man["description"]) <= 100, "manifest description too long for the registry copy")
pk = srv.get("packages", [])
check(len(pk) == 1, "exactly one package expected")
for p in pk:
    check(p.get("registryType") == "mcpb", "registryType must be mcpb")
    ident = p.get("identifier", "")
    check(ident.startswith("https://github.com/KrishnaDistributedcomputing/local-ai-pc-manager/releases/download/"), "identifier must be a release URL of this repository")
    check(ident.endswith(f"/v{cargo}/process-manager-{cargo}.mcpb"), "identifier must end with /v<version>/process-manager-<version>.mcpb")
    check("mcp" in ident.lower(), "the registry requires 'mcp' in the URL")
    check(re.fullmatch(r"[a-f0-9]{64}", p.get("fileSha256", "")) is not None, "fileSha256 must be 64 lowercase hex characters")
    check(p.get("transport", {}).get("type") == "stdio", "transport must be stdio")
check(man["server"]["mcp_config"]["args"] == ["--mcp"], "the MCPB package must be read-only (args exactly --mcp)")
check(man["compatibility"]["platforms"] == ["win32"], "platforms must be win32")
check((ROOT / "vscode-extension" / "media" / "icon.png").exists(), "icon missing")

if schema_path:
    import jsonschema

    jsonschema.validate(srv, json.loads(schema_path.read_text(encoding="utf-8")))
    print("schema: valid")

if errors:
    print("FAILED:")
    for e in errors:
        print(" -", e)
    sys.exit(1)
print(f"ok: {sj_path} (version {cargo}, name {srv['name']}, description {len(srv['description'])} chars)")
