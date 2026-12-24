#!/usr/bin/env python3
"""End-to-end smoke test of the MCP server over stdio.

    TOOLBOX_DEMO=1 python3 tools/mcp_smoke.py target/debug/procwell [transcript.txt]

Drives the real executable (Linux preview build with sample data, or a Windows build on Windows):
initialize, tools/list, every read tool, resources, prompts, the redaction of the demo user name, and the
action tools in all three confirmation modes (not enabled / token / elicitation). Exit code 0 = all passed.
"""
import json, subprocess, sys, os

exe = sys.argv[1]
out_path = sys.argv[2] if len(sys.argv) > 2 else None
log = []
fails = []


def say(s=""):
    log.append(s)
    print(s)


def check(ok, what):
    say(("PASS  " if ok else "FAIL  ") + what)
    if not ok:
        fails.append(what)


RAW = []


class Server:
    def __init__(self, *args, env=None):
        e = dict(os.environ)
        e.update(env or {})
        self.p = subprocess.Popen([exe, "--mcp", *args], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=e, text=True, bufsize=1)
        self.n = 0

    def send(self, obj):
        self.p.stdin.write(json.dumps(obj) + "\n")
        self.p.stdin.flush()

    def recv(self):
        line = self.p.stdout.readline()
        return json.loads(line) if line else None

    def request(self, method, params=None, show=True, answer=None):
        self.n += 1
        rid = self.n
        self.send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}})
        while True:
            m = self.recv()
            if m is None:
                raise RuntimeError("server closed")
            if m.get("method") and "id" in m:  # server -> client request
                say("  <- server request: " + json.dumps(m)[:300])
                reply = answer(m) if answer else {"error": {"code": -32601, "message": "no"}}
                self.send({"jsonrpc": "2.0", "id": m["id"], **reply})
                continue
            if m.get("id") == rid:
                RAW.append(json.dumps(m))
                return m

    def call(self, name, args=None, **kw):
        r = self.request("tools/call", {"name": name, "arguments": args or {}}, **kw)
        return r

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=10)


def text_of(r):
    return json.loads(r["result"]["content"][0]["text"])


def show(title, r, limit=420):
    body = r["result"]["content"][0]["text"] if "result" in r else json.dumps(r)
    say(f"-> {title}: {body[:limit]}{'…' if len(body) > limit else ''}")


env = {"TOOLBOX_DEMO": "1", "TOOLBOX_BATTERY": "", "USER": "dana", "HOSTNAME": "DANA-LAPTOP"}
cfg = os.environ.get("TOOLBOX_CONFIG_DIR")
if cfg:
    # Seed the self-healing log (tab separated: unix time, stamp, kind, check, text) so the findings tool has something to say.
    import time
    now = int(time.time())
    os.makedirs(cfg, exist_ok=True)
    with open(os.path.join(cfg, "self-healing.log"), "w") as f:
        f.write(f"{now-7200}\tx\tcheck\tdisk\tC: has 40% free\n")
        f.write(f"{now-3600}\tx\tproblem\tdisk\tC: is down to 9 GB free (under dana's profile too)\n")
        f.write(f"{now-1800}\tx\tproblem\tservices\tGoogle Update Service stopped\n")
        f.write(f"{now-900}\tx\tfixed\tservices\tGoogle Update Service restarted\n")
say("== Server 1: read-only (no --allow-actions), client without elicitation, protocol 2025-06-18")
s = Server(env=env)
r = s.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}})
say("-> initialize: " + json.dumps(r["result"])[:400])
check(r["result"]["protocolVersion"] == "2025-06-18" and r["result"]["serverInfo"]["name"] == "procwell", "initialize negotiates 2025-06-18")
s.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
r = s.request("ping")
check(r["result"] == {}, "ping")
r = s.request("tools/list")
names = [t["name"] for t in r["result"]["tools"]]
say("-> tools/list: " + ", ".join(names))
check(all(t["annotations"]["readOnlyHint"] for t in r["result"]["tools"]), "every listed tool is read-only")
check(not any(n in names for n in ["end_process", "open_settings_page", "suspend_process", "resume_process", "end_process_tree"]), "action tools are hidden without --allow-actions")
check(len(names) == 24, "24 read tools listed")
check(all(n in names for n in ["memory_breakdown", "disk_usage", "who_uses_file", "trust_check"]), "v0.14.0 read tools are listed")
check(all(n in names for n in ["process_modules", "find_dll", "process_signatures", "network_endpoints", "startup_entries"]), "v0.12.0 read tools are listed")
check("snapshot_processes" in names, "snapshot_processes is listed without --allow-actions")
for name, args in [
    ("system_summary", {}),
    ("quick_status", {}),
    ("list_top_processes", {"sort_by": "memory", "limit": 5}),
    ("list_top_processes", {"sort_by": "cpu", "limit": 3, "group_by_name": False}),
    ("get_process", {"pid": 14212}),
    ("process_tree", {"max_depth": 3, "max_nodes": 15}),
    ("process_tree", {"root_pid": 9832}),
    ("gpu_status", {}),
    ("battery_status", {}),
    ("battery_history", {"range": "week"}),
    ("usage_trends", {"range": "today"}),
    ("startup_apps", {}),
    ("services_summary", {}),
    ("security_status", {"include_details": False}),
    ("installed_apps", {"query": "code", "limit": 5}),
    ("recent_health_findings", {"limit": 5}),
    ("snapshot_processes", {"top_n": 5}),
    ("process_modules", {"pid": 14212}),
    ("find_dll", {"query": "ntdll.dll"}),
    ("process_signatures", {}),
    ("network_endpoints", {}),
    ("startup_entries", {}),
]:
    r = s.call(name, args)
    ok = "result" in r and r["result"]["isError"] is False
    show(name + " " + json.dumps(args), r)
    check(ok, f"{name} {json.dumps(args)} answers")
blob = "\n".join(RAW).lower()
check("dana" not in blob, "no reply so far contains the user name 'dana' (the demo data has it in paths and the env has USER=dana)")
check("dana-laptop" not in blob, "no reply contains the PC name")
r = s.call("get_process", {"pid": 6208})
t = r["result"]["content"][0]["text"]
check("dana" not in t.lower() and "<user>" in t, "profile folder in a program path is redacted to <user>")

# --- v0.11.0: process snapshot (tool and resource), JSON and Markdown, redaction and schema
r = s.call("snapshot_processes", {"top_n": 3})
t = r["result"]["content"][0]["text"]
snap = json.loads(t)
check(snap["schema_version"] == 2 and snap["summary"]["top_n"] == 3 and len(snap["summary"]["top_cpu"]) == 3, "snapshot_processes json: schema_version 2, top_n honoured")
check(len(snap["processes"]) == snap["summary"]["process_count"] and snap["summary"]["processes_omitted"] == 0, "snapshot lists every process")
check(set(snap["processes"][0]) == {"pid", "parent_pid", "name", "exe_path", "cpu_percent", "memory_mb", "start_time", "status", "flags", "signature"}, "snapshot process fields")
check("dana" not in t.lower() and "<user>" in t, "snapshot json is redacted (profile folder -> <user>)")
check(isinstance(snap.get("network_endpoints"), list) and isinstance(snap.get("startup_entries"), list), "snapshot schema 2 has network_endpoints and startup_entries")
check('"command_line"' not in t and "cmdline" not in t.lower(), "snapshot has no command-line field")
try:
    import jsonschema
    schema = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "docs", "snapshot.schema.json")))
    jsonschema.validate(snap, schema)
    check(True, "snapshot validates against docs/snapshot.schema.json")
except ImportError:
    say("   (jsonschema is not installed: schema validation skipped)")
r = s.call("snapshot_processes", {"format": "md"})
md = r["result"]["content"][0]["text"]
check(md.startswith("# Process snapshot") and all(h in md for h in ["## Summary", "## Top ", "## Flagged processes", "## All processes"]), "snapshot_processes md is a Markdown report (plain text)")
check("dana" not in md.lower() and "<user>" in md, "snapshot markdown is redacted")
r = s.call("snapshot_processes", {"format": "xml"})
check(r["result"]["isError"] is True, "snapshot_processes rejects an unknown format")
rl = s.request("resources/list")
check("procwell://snapshot/latest" in [x["uri"] for x in rl["result"]["resources"]], "resource procwell://snapshot/latest is listed")
for uri in ["procwell://snapshot/latest", "process-manager://snapshot/latest", "processmanager://snapshot/latest"]:
    rr = s.request("resources/read", {"uri": uri}, show=False)
    ok = "result" in rr and json.loads(rr["result"]["contents"][0]["text"])["schema_version"] == 2
    check(ok, "resource read " + uri)

r = s.call("get_process", {"pid": 99999999})
check(r["result"]["isError"] is True, "unknown PID is a tool error, not a crash")
r = s.call("list_top_processes", {"limit": "many"})
check(r["result"]["isError"] is True, "bad argument type is a tool error")
r = s.call("end_process", {"pid": 14212, "name": "chrome.exe"})
check("error" in r and r["error"]["code"] == -32602, "end_process is unknown when actions are off")
r = s.request("resources/list")
uris = [x["uri"] for x in r["result"]["resources"]]
say("-> resources/list: " + ", ".join(uris))
for u in uris:
    rr = s.request("resources/read", {"uri": u})
    check(json.loads(rr["result"]["contents"][0]["text"]) is not None, "resource " + u)
r = s.request("prompts/list")
pn = [p["name"] for p in r["result"]["prompts"]]
say("-> prompts/list: " + ", ".join(pn))
for p in pn:
    rr = s.request("prompts/get", {"name": p, "arguments": {}})
    check(rr["result"]["messages"][0]["content"]["text"].startswith(("Work out", "Check", "Run")), "prompt " + p)
r = s.request("nope")
check(r["error"]["code"] == -32601, "unknown method -> -32601")
s.p.stdin.write("this is not json\n")
s.p.stdin.flush()
bad = s.recv()
check(bad["error"]["code"] == -32700, "invalid JSON -> -32700, server keeps running")
check(s.request("ping")["result"] == {}, "still alive after the bad line")
s.close()
check(s.p.returncode == 0, "exits 0 when stdin closes")

say("")
say("== Server 2: --allow-actions, client WITHOUT elicitation (token flow)")
s = Server("--allow-actions", env=env)
s.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "smoke", "version": "1"}})
r = s.request("tools/list")
tools = {t["name"]: t for t in r["result"]["tools"]}
check("end_process" in tools and tools["end_process"]["annotations"]["destructiveHint"] is True, "end_process listed, destructiveHint true")
check("open_settings_page" in tools, "open_settings_page listed")
r = s.call("end_process", {"pid": 4, "name": "System"})
show("end_process System", r)
check(r["result"]["isError"] and "protected" in r["result"]["content"][0]["text"], "System is refused")
r = s.call("end_process", {"pid": 1560, "name": "svchost.exe"})
check(r["result"]["isError"], "svchost.exe is refused")
r = s.call("end_process", {"pid": 14212, "name": "firefox.exe"})
check(r["result"]["isError"] and "not firefox.exe" in r["result"]["content"][0]["text"], "wrong name for the PID is refused")
r = s.call("end_process", {"pid": 14212, "name": "chrome.exe"})
show("end_process chrome (preview)", r)
v = text_of(r)
check(v["status"] == "confirmation_required" and len(v["confirm_token"]) == 16, "first call returns a preview and a token, nothing is ended")
r = s.call("end_process", {"pid": 14212, "name": "chrome.exe", "confirm_token": "0000000000000000"})
check(r["result"]["isError"], "a wrong token is refused")
r = s.call("end_process", {"pid": 14212, "name": "chrome.exe", "confirm_token": v["confirm_token"]})
show("end_process chrome (with token)", r)
check(r["result"]["isError"] and "not supported on this platform" in r["result"]["content"][0]["text"], "with the token it tries (the Linux preview build cannot end processes)")
r = s.call("end_process", {"pid": 14212, "name": "chrome.exe", "confirm_token": v["confirm_token"]})
check(r["result"]["isError"], "the token cannot be used twice")
r = s.call("open_settings_page", {"page": "windows_update"})
v = text_of(r)
check(v["status"] == "confirmation_required", "open_settings_page asks first")
r = s.call("open_settings_page", {"page": "windows_update", "confirm_token": v["confirm_token"]})
show("open_settings_page (token)", r)
check(r["result"]["isError"] and "preview build" in r["result"]["content"][0]["text"], "with the token it opens (the preview build only reports it)")
r = s.call("open_settings_page", {"page": "c:\\windows\\system32\\cmd.exe"})
check(r["result"]["isError"], "a page outside the list is refused")
s.close()

say("")
say("== Server 3: --allow-actions, client WITH elicitation (asks the person)")
s = Server("--allow-actions", env=env)
s.request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {"elicitation": {}}, "clientInfo": {"name": "smoke", "version": "1"}})
asked = []


def decline(m):
    asked.append(m)
    return {"result": {"action": "decline"}}


def accept(m):
    asked.append(m)
    return {"result": {"action": "accept", "content": {"confirm": True}}}


r = s.call("end_process", {"pid": 14212, "name": "chrome.exe"}, answer=decline)
check(asked and asked[-1]["method"] == "elicitation/create", "the client is asked through elicitation/create")
check(text_of(r)["status"] == "declined", "decline -> nothing changed")
r = s.call("end_process", {"pid": 14212, "name": "chrome.exe"}, answer=accept)
check(r["result"]["isError"] and "not supported on this platform" in r["result"]["content"][0]["text"], "accept -> it tries to end it (preview build cannot)")
r = s.call("open_settings_page", {"page": "battery"}, answer=lambda m: {"error": {"code": -32601, "message": "no elicitation"}})
check(text_of(r)["status"] == "confirmation_required", "a client whose elicitation fails falls back to the token flow")
s.close()

say("")
log_dir = os.environ.get("TOOLBOX_CONFIG_DIR") or os.path.join(os.path.expanduser("~"), ".config", "windows-toolbox")
lp = os.path.join(log_dir, "mcp-actions.log")
if os.path.exists(lp):
    say("== action log (" + lp + ")")
    for l in open(lp).read().splitlines()[-12:]:
        say("   " + l)
    check(any("end_process" in l and "refused" in l for l in open(lp)), "refusals and outcomes are written to mcp-actions.log")

say("")
say("RESULT: " + ("ALL PASSED" if not fails else f"{len(fails)} FAILED: " + "; ".join(fails)))
if out_path:
    open(out_path, "w").write("\n".join(log) + "\n")
sys.exit(1 if fails else 0)
