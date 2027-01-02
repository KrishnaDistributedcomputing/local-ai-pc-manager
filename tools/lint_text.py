#!/usr/bin/env python3
"""Text style lint for Procwell (docs/TEXT_STYLE.md).

Checks the mechanically checkable parts of Krishna's text style rules in the
user-facing strings of src/**/*.rs and in docs/HELP.md, README.md and CHANGELOG.md.

Usage:
    python3 tools/lint_text.py [--root DIR] [--strict] [--list-rules] [--summary]

Output lines look like  file:line:rule: severity: message
Errors make the exit code 1. Warnings are printed and only fail with --strict.

Inline exceptions (use sparingly, and say why):
    Rust:      // lint-text: allow <rule>[,<rule>]      on the same or the previous line
    Markdown:  <!-- lint-text: allow <rule> -->          on the same or the previous line
    <rule> may be "all" to allow every rule on that line.

Acronyms that may stay in capitals are listed in tools/lint_text_allow.txt.
Standard library only.
"""
from __future__ import annotations

BT = chr(96)

import argparse
import os
import re
import sys
from collections import Counter

RULES = {
    "all-caps": "No ALL CAPS words or labels of 4 or more letters (acronyms allowlisted).",
    "all-caps-transform": "Displayed text must not be turned into capitals with to_uppercase().",
    "link-text": "Link text must describe the target; no 'click here', 'read more', 'here', 'this link'.",
    "sentence-length": "Sentences over 25 words warn; over 40 words are an error.",
    "paragraph-length": "Paragraphs over 6 sentences are an error.",
    "bullet-capital": "Bullets start with a capital letter.",
    "bullet-punctuation": "Bullets in one list end consistently (all with a period, or none).",
    "bullet-length": "Bullets stay brief: at most about 2 lines (160 characters).",
    "underline": ".underline() is only allowed on links.",
    "italics": "Italics are used sparingly (warning when a file uses .italics() more than 3 times).",
    "font-size": "Body text is 14-16 px; no text outside 11-40 px.",
    "font-family": "No decorative, script or novelty fonts.",
    "text-size-adjustable": "The user can change the text size (a zoom or text scale setting).",
    "branding-ai": "Branding surfaces must not use AI as a headline or product pitch "
                   "(README title/first paragraph, extension displayName/description, "
                   "server.json description).",
}

# Word-boundary "AI" used as branding hype (not "Local AI PC Manager" historical names elsewhere).
AI_WORD_RE = re.compile(r"(?<![A-Za-z0-9])AI(?![A-Za-z0-9])")

DEFAULT_ACRONYMS = """
CPU GPU RAM MCP USB SSD HDD DNS TCP UDP VPN JSON CSV PDF API URL SHA MSIX UAC BIOS NTFS
ETW WMI PID HTML HTTP HTTPS TLS SSL SSH SQL XML YAML CLI GUI DLL EXE MSI
HKLM HKCU HKCR WOW6432NODE DPAPI SCM WER COM RPC SMB DHCP MAC TPM UEFI SMBIOS ACPI NVML
CUDA VRAM AMD GUID UUID SID ACL DACL TOCTOU RAII UTF NVME SATA SCSI RAID
SMART WLAN WIFI LAN WAN NAT ICMP QR SVG PNG JPEG WEBP ZIP BITS WUA CIM SFC DISM CHKDSK
LLM LLMS GGUF RAG OCR TTS STT SDK IDE VSIX MCPB MSVC GNU ASLR DEP CFG CET
NXCOMPAT DYNAMICBASE HIGHENTROPYVA GUARD DELAYLOAD HEAP APPDATA
NVIDIA INTEL REALTEK AMD64 ARM64 POWERSHELL MSIEXEC
ESTABLISHED LISTEN CLOSED CLOSING APPCRASH APPHANG WORKGROUP LION NIMH LIPO LIPOLY
BREAKPOINT MEMORY_MANAGEMENT
"""

UI_CALLS = {
    "label", "heading", "button", "small_button", "hyperlink", "hyperlink_to", "on_hover_text",
    "on_disabled_hover_text", "on_hover_ui", "selectable_label", "selectable_value", "checkbox",
    "radio", "radio_value", "hint_text", "RichText", "Label", "Button", "CollapsingHeader",
    "Window", "menu_button", "Link", "Hyperlink", "caption", "muted", "semi", "strong", "h1", "h2",
    "h3", "page_header", "section_title", "pill", "notice", "table_head", "disclosure", "toggle",
    "strong_text", "small", "body", "card_title", "empty_state", "stat", "badge", "chip", "link",
    "weak", "colored_label", "monospace", "group_title", "primary_button", "secondary_button",
}
GUIDE_FIELDS = {
    "title", "what", "windows", "flow", "thread", "refresh", "admin", "safety", "concept",
    "concept_body", "summary", "tip", "steps", "heading", "body", "text", "desc", "description",
}
LINK_CALLS = {"hyperlink", "hyperlink_to", "Hyperlink", "Link", "link"}
BANNED_LINK_EXACT = {"click here", "read more", "here", "this link", "link", "more", "learn more"}
DECORATIVE_FONTS = [
    "comic", "papyrus", "script", "cursive", "handwriting", "handwritten", "brush", "decorative",
    "novelty", "fantasy", "impact", "chiller", "jokerman", "curlz", "kristen", "bradley", "lobster",
    "pacifico", "dancing", "caveat", "marker", "graffiti", "stencil", "blackletter",
]
ITALICS_PER_FILE = 3
BULLET_MAX = 160
SENTENCE_WARN = 25
SENTENCE_ERROR = 40
PARAGRAPH_MAX = 6

ALLOW_RE = re.compile(r"lint-text:\s*allow\s+([A-Za-z0-9_,\-\s]+)")


class Finding:
    __slots__ = ("path", "line", "rule", "severity", "message")

    def __init__(self, path, line, rule, severity, message):
        self.path, self.line, self.rule, self.severity, self.message = path, line, rule, severity, message


class Lit:
    __slots__ = ("line", "text", "start", "end")

    def __init__(self, line, text, start, end):
        self.line, self.text, self.start, self.end = line, text, start, end


def scan_rust(src):
    """Return (literals, code). code is src with comments and literal contents blanked
    (newlines kept), so bracket matching is not confused by text."""
    lits = []
    code = list(src)
    i, n, line = 0, len(src), 1

    def blank(a, b):
        for k in range(a, b):
            if code[k] != "\n":
                code[k] = " "

    def ident_char(ch):
        return ch.isalnum() or ch == "_"

    while i < n:
        c = src[i]
        if c == "\n":
            line += 1
            i += 1
            continue
        if src.startswith("//", i):
            j = src.find("\n", i)
            j = n if j < 0 else j
            blank(i, j)
            i = j
            continue
        if src.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if src.startswith("/*", j):
                    depth += 1
                    j += 2
                elif src.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            line += src.count("\n", i, j)
            blank(i, j)
            i = j
            continue
        boundary = i == 0 or not ident_char(src[i - 1])
        m = re.match(r'b?r(#*)"', src[i:i + 16]) if boundary else None
        if m:
            hashes = m.group(1)
            body = i + len(m.group(0))
            close = '"' + hashes
            j = src.find(close, body)
            j = n if j < 0 else j
            lits.append(Lit(line, src[body:j], i, j + len(close)))
            line += src.count("\n", i, j)
            blank(body, j)
            i = j + len(close)
            continue
        if c == '"' or (c == "b" and boundary and i + 1 < n and src[i + 1] == '"'):
            start = i
            j = i + (2 if c == "b" else 1)
            buf = []
            while j < n and src[j] != '"':
                if src[j] == "\\" and j + 1 < n:
                    e = src[j + 1]
                    if e == "\n":
                        j += 2
                        while j < n and src[j] in " \t\r\n":
                            j += 1
                        continue
                    if e == "u":
                        k = src.find("}", j)
                        buf.append(" ")
                        j = (k + 1) if k > 0 else j + 2
                        continue
                    if e == "x":
                        buf.append(" ")
                        j += 4
                        continue
                    buf.append({"n": "\n", "t": "\t", "r": "\r"}.get(e, e))
                    j += 2
                    continue
                buf.append(src[j])
                j += 1
            lits.append(Lit(line, "".join(buf), start, j + 1))
            line += src.count("\n", start, j + 1)
            blank(start + (2 if c == "b" else 1), j)
            i = j + 1
            continue
        if c == "'":
            m = re.match(r"'(\\.|[^\\'])'", src[i:i + 8])
            if m:
                blank(i + 1, i + len(m.group(0)) - 1)
                i += len(m.group(0))
                continue
        i += 1
    return lits, "".join(code)


IDENT = re.compile(r"([A-Za-z_][A-Za-z0-9_]*)\s*(!)?\s*$")


def enclosing_calls(code, pos):
    """Names of the calls/macros whose argument list contains pos, innermost first."""
    names = []
    dp = db = dc = 0
    k = pos - 1
    steps = 0
    while k >= 0 and steps < 40000:
        steps += 1
        ch = code[k]
        if ch == ")":
            dp += 1
        elif ch == "]":
            db += 1
        elif ch == "}":
            dc += 1
        elif ch == "(":
            if dp:
                dp -= 1
            else:
                m = IDENT.search(code[max(0, k - 80):k])
                names.append(m.group(1) if m else "")
        elif ch == "[":
            if db:
                db -= 1
        elif ch == "{":
            if dc:
                dc -= 1
            else:
                break
        elif ch == ";" and not (dp or db or dc):
            break
        k -= 1
    return names


def statement_start(code, pos):
    depth = 0
    k = pos - 1
    while k >= 0:
        ch = code[k]
        if ch in ")]}":
            depth += 1
        elif ch in "([{":
            if depth == 0:
                return k + 1
            depth -= 1
        elif ch == ";" and depth == 0:
            return k + 1
        k -= 1
    return 0


def statement_text(code, pos):
    st = statement_start(code, pos)
    depth = 0
    k = pos
    while k < len(code):
        ch = code[k]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            if depth == 0:
                break
            depth -= 1
        elif ch == ";" and depth == 0:
            break
        k += 1
    return code[st:k]


def is_test_region(code, pos, path):
    p = path.replace("\\", "/")
    b = os.path.basename(p)
    if b.endswith("tests.rs") or "/tests/" in p or b in ("bench_tests.rs", "fuzz_tests.rs"):
        return True
    for m in re.finditer(r"#\[cfg\(test\)\]", code[:pos]):
        # Only an inline `mod tests { ... }` or a test fn body counts; `mod bench_tests;` does not.
        ob = code.find("{", m.end())
        sc = code.find(";", m.end())
        if ob < 0 or (0 <= sc < ob):
            continue
        depth = 0
        k = ob
        while k < len(code):
            if code[k] == "{":
                depth += 1
            elif code[k] == "}":
                depth -= 1
                if depth == 0:
                    break
            k += 1
        if ob < pos < k:
            return True
    return False


ABBREV = {"e.g", "i.e", "etc", "vs", "mr", "mrs", "dr", "st", "no", "approx", "fig", "cf"}


def split_sentences(text):
    text = text.strip()
    if not text:
        return []
    parts = re.split(r"(?<=[.!?])[\"')\]]*\s+(?=[\"'(\[*]*[A-Z0-9])", text)
    out = []
    for p in parts:
        p = p.strip()
        if not p:
            continue
        if out:
            ws = out[-1].split()
            last = re.sub(r"[.!?]+$", "", ws[-1]).lower() if ws else ""
            if last in ABBREV:
                out[-1] += " " + p
                continue
        out.append(p)
    return out


def words(sentence):
    s = re.sub(r"\{[^{}]*\}", " X ", sentence)
    s = re.sub(BT + "[^" + BT + "]*" + BT, " X ", s)
    return [w for w in re.split(r"\s+", s) if re.search(r"[\w\d]", w)]


def prose_like(text):
    return len(words(text)) >= 4


class Checker:
    def __init__(self, root, acronyms):
        self.root = root
        self.acronyms = acronyms
        self.findings = []
        self.allows = {}

    def rel(self, path):
        return os.path.relpath(path, self.root).replace("\\", "/")

    def load_allows(self, path, lines):
        per_line = {}
        for idx, ln in enumerate(lines, 1):
            m = ALLOW_RE.search(ln)
            if m:
                per_line[idx] = {r.strip() for r in re.split(r"[,\s]+", m.group(1)) if r.strip()}
        self.allows[path] = per_line

    def allowed(self, path, line, rule):
        per = self.allows.get(path, {})
        for ln in (line, line - 1):
            rules = per.get(ln)
            if rules and (rule in rules or "all" in rules):
                return True
        return False

    def add(self, path, line, rule, severity, message):
        if self.allowed(path, line, rule):
            return
        self.findings.append(Finding(self.rel(path), line, rule, severity, message))

    def check_caps(self, path, line, text):
        for w in re.findall(r"[A-Za-z][A-Za-z0-9_\-]*", text):
            parts = re.split(r"[\-_]", w)
            letters = [ch for ch in w if ch.isalpha()]
            if len(letters) < 4 or not all(ch.isupper() for ch in letters):
                continue
            if w.upper() in self.acronyms:
                continue
            if all((not p) or p.upper() in self.acronyms or p.isdigit() for p in parts):
                continue
            self.add(path, line, "all-caps", "error",
                     f"'{w}' is in capitals; use sentence case or Title case "
                     "(or add a real acronym to tools/lint_text_allow.txt)")

    def check_sentences(self, path, line, text):
        for s in split_sentences(text):
            n = len(words(s))
            if n > SENTENCE_ERROR:
                self.add(path, line, "sentence-length", "error", f"sentence has {n} words (limit 40): \"{s[:70]}...\"")
            elif n > SENTENCE_WARN:
                self.add(path, line, "sentence-length", "warning",
                         f"sentence has {n} words (prefer under 25): \"{s[:70]}...\"")

    def check_paragraph(self, path, line, text):
        n = len(split_sentences(text))
        if n > PARAGRAPH_MAX:
            self.add(path, line, "paragraph-length", "error", f"paragraph has {n} sentences (limit 6); split it")

    def check_banned_link(self, path, line, text, is_link):
        t = re.sub(r"[.!\u2026]+$", "", text.strip()).strip().lower()
        if is_link and t in BANNED_LINK_EXACT:
            self.add(path, line, "link-text", "error", f"link text '{text.strip()}' does not describe the target")
        elif not is_link and t in ("click here", "this link", "read more"):
            self.add(path, line, "link-text", "error",
                     f"'{text.strip()}' is generic; name what opens, for example 'Show details'")


def line_of(src, pos):
    return src.count("\n", 0, pos) + 1


def check_rust_file(ck, path):
    with open(path, encoding="utf-8") as f:
        src = f.read()
    lines = src.split("\n")
    ck.load_allows(path, lines)
    lits, code = scan_rust(src)
    is_guide = os.path.basename(path) == "guide.rs"

    for lit in lits:
        if is_test_region(code, lit.start, path):
            continue
        calls = enclosing_calls(code, lit.start)
        if calls and calls[0] in ("env", "option_env", "include_str", "include_bytes", "concat"):
            continue
        ui = any(c in UI_CALLS for c in calls)
        st = statement_start(code, lit.start)
        stmt_head = code[st:lit.start]
        if not ui and is_guide:
            fm = re.search(r"([A-Za-z_][A-Za-z0-9_]*)\s*:\s*&?\s*$", stmt_head)
            if fm and fm.group(1) in GUIDE_FIELDS:
                ui = True
        if not ui:
            cm = re.search(r"const\s+([A-Z0-9_]+)\s*:\s*&(?:'static\s+)?str\s*=\s*$", stmt_head)
            if cm and re.search(r"HELP|GUIDE|TIP|INTRO|ABOUT|EXPLAIN", cm.group(1)):
                ui = True
        if not ui and calls and calls[0] == "":
            op = code.rfind("[", st, lit.start)
            if op >= 0:
                before = code[max(0, op - 300):op]
                if re.search(r"\bfor\b", before) and re.search(r"table_head|header|\.label\(|RichText", code[op:op + 600]):
                    ui = True
            if not ui and os.path.basename(path) == "main.rs" and re.match(r"\s*,\s*vec!", code[lit.end:lit.end + 60]):
                ui = True  # sidebar group title: ("MONITOR", vec![...])
        if not ui:
            continue
        visible = re.sub(r"[\ue000-\uf8ff]", "", lit.text)
        if not re.search(r"[A-Za-z]", visible):
            continue
        if re.search(r"[\\/]", visible) and " " not in visible.strip():
            continue
        caps_src = re.sub(r"\{[^{}]*\}", " ", visible)
        caps_src = re.sub(r"\S*" + "\\" + r"\S*", " ", caps_src)  # registry keys and folder paths
        ck.check_caps(path, lit.line, caps_src)
        is_link = any(c in LINK_CALLS for c in calls[:2])
        ck.check_banned_link(path, lit.line, visible, is_link)
        for para in re.split(r"\n\s*\n", visible):
            if prose_like(para):
                ck.check_sentences(path, lit.line, para)
                ck.check_paragraph(path, lit.line, para)
        bl = [(lit.line, b) for b in visible.split("\n") if re.match(r"\s*([\u2022\-\*]|\d+[.)])\s+", b)]
        if bl and "\n" in visible:
            check_bullets(ck, path, bl)

    for m in re.finditer(r"\.\s*(to_uppercase|to_ascii_uppercase)\s*\(\s*\)", code):
        ln = line_of(src, m.start())
        if is_test_region(code, m.start(), path):
            continue
        stmt = statement_text(code, m.start())
        calls = enclosing_calls(code, m.start())
        st = statement_start(code, m.start())
        before = code[max(0, st - 300):st]
        display = any(c in UI_CALLS for c in calls) or re.search(
            r"\b(label|RichText|table_head|heading|button)\b", stmt) or re.search(r"\.header\(", before)
        if display:
            ck.add(path, ln, "all-caps-transform", "error",
                   "text shown in the UI is converted to capitals; show it in sentence or Title case")

    italics = 0
    for m in re.finditer(r"\.\s*(underline|italics)\s*\(\s*\)", code):
        ln = line_of(src, m.start())
        if is_test_region(code, m.start(), path):
            continue
        if m.group(1) == "italics":
            italics += 1
            continue
        stmt = statement_text(code, m.start())
        calls = enclosing_calls(code, m.start())
        if not (any(c in LINK_CALLS for c in calls) or re.search(r"hyperlink|Hyperlink|\blink\b|Link::", stmt)):
            ck.add(path, ln, "underline", "error", ".underline() on text that is not a link; underlines look like links")
    if italics > ITALICS_PER_FILE:
        ck.add(path, 1, "italics", "warning", f".italics() used {italics} times in this file; use italics sparingly")

    font_rx = re.compile(r"FontId::(?:new|proportional|monospace)\(\s*(\d+(?:\.\d+)?)")
    size_rx = re.compile(r"\.size\(\s*(\d+(?:\.\d+)?)\s*\)")
    clamp_rx = re.compile(r"\.clamp\(\s*(\d+(?:\.\d+)?)\s*,\s*(\d+(?:\.\d+)?)\s*\)")
    for m in font_rx.finditer(code):
        if not is_test_region(code, m.start(), path):
            check_size(ck, path, line_of(src, m.start()), float(m.group(1)), code, m.start())
    for m in re.finditer(r"TextStyle::Body\s*,\s*(?:[A-Za-z_][A-Za-z0-9_:]*\(\s*)?(\d+(?:\.\d+)?)", code):
        if not is_test_region(code, m.start(), path):
            v = float(m.group(1))
            if not 14.0 <= v <= 16.0:
                ck.add(path, line_of(src, m.start()), "font-size", "error", f"body text is {v:g} px; body text must be 14-16 px")
    for m in size_rx.finditer(code):
        if is_test_region(code, m.start(), path):
            continue
        st = statement_start(code, m.start())
        ctx = code[st:m.start()]
        if re.search(r"(Vec2|vec2|Rect|from_min_size|from_center_size|min_size|max_size)\s*$", ctx[-30:]):
            continue
        if not re.search(r"RichText|FontId|TextFormat|Label|Button|\b(semi|caption|muted|strong|h1|h2)\s*\(", ctx):
            continue
        check_size(ck, path, line_of(src, m.start()), float(m.group(1)), code, m.start())
    for m in clamp_rx.finditer(code):
        if is_test_region(code, m.start(), path):
            continue
        ls = code.rfind("\n", 0, m.start()) + 1
        le = code.find("\n", m.start())
        line = code[ls:le if le > 0 else len(code)]
        if "FontId" in line or "font" in line:
            for g in m.groups():
                check_size(ck, path, line_of(src, m.start()), float(g), code, m.start())
    for m in re.finditer(r'FontFamily::Name\(\s*"([^"]+)"', src):
        if any(d in m.group(1).lower() for d in DECORATIVE_FONTS):
            ck.add(path, line_of(src, m.start()), "font-family", "error", f"font family '{m.group(1)}' looks decorative")
    for m in re.finditer(r'include_bytes!\(\s*"[^"]*fonts/([^"]+)"', src):
        if any(d in m.group(1).lower() for d in DECORATIVE_FONTS):
            ck.add(path, line_of(src, m.start()), "font-family", "error",
                   f"font '{m.group(1)}' looks decorative, script or novelty")


def check_size(ck, path, ln, v, code, pos):
    ls = code.rfind("\n", 0, pos) + 1
    le = code.find("\n", pos)
    line = code[ls:le if le > 0 else len(code)]
    if "TextStyle::Body" in line:
        if not 14.0 <= v <= 16.0:
            ck.add(path, ln, "font-size", "error", f"body text is {v:g} px; body text must be 14-16 px")
        return
    if v < 11.0 or v > 40.0:
        ck.add(path, ln, "font-size", "error", f"text size {v:g} px is outside 11-40 px")


def bullet_text(b):
    return re.sub(r"^\s*([\u2022\-\*+]|\d+[.)])\s+", "", b).strip()


def check_bullets(ck, path, items):
    ends = []
    for ln, b in items:
        t = bullet_text(b)
        if not t:
            continue
        stripped = re.sub(r"^[*_\"'(]+", "", t)
        stripped = re.sub(r"^[\ue000-\uf8ff]+\s*", "", stripped)
        fl = stripped[:1]
        if fl and fl.isalpha() and fl.islower() and not t.startswith(BT):
            ck.add(path, ln, "bullet-capital", "error", f"bullet starts with a lowercase letter: \"{t[:50]}\"")
        plain = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", t)
        plain = plain.replace("*", "").replace("_", "").replace(BT, "")
        if len(plain) > BULLET_MAX:
            ck.add(path, ln, "bullet-length", "warning",
                   f"bullet is {len(plain)} characters (keep to about 2 lines, {BULLET_MAX})")
        tail = plain.rstrip()[-1:] if plain.rstrip() else ""
        ends.append((ln, tail))
    if len(ends) >= 2:
        kinds = {"period" if e == "." else "none" for _, e in ends if e not in ":"}
        if "period" in kinds and "none" in kinds:
            ck.add(path, ends[0][0], "bullet-punctuation", "warning",
                   "bullets in this list mix ending periods and no punctuation; punctuate them consistently")


def strip_md_inline(s):
    s = re.sub(BT + "[^" + BT + "]*" + BT, " x ", s)
    s = re.sub(r"!\[[^\]]*\]\([^)]*\)", "", s)
    s = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", s)
    s = re.sub(r"<https?://[^>]*>", " URL ", s)
    s = re.sub(r"https?://\S+", " URL ", s)
    return s


def check_markdown(ck, path):
    with open(path, encoding="utf-8") as f:
        lines = f.read().split("\n")
    ck.load_allows(path, lines)
    in_code = False
    para = []
    bullets = []

    def flush_para():
        if para:
            text = " ".join(t for _, t in para)
            ck.check_sentences(path, para[0][0], text)
            ck.check_paragraph(path, para[0][0], text)
            para.clear()

    def flush_bullets():
        if bullets:
            check_bullets(ck, path, [tuple(b) for b in bullets])
            bullets.clear()

    for idx, raw in enumerate(lines, 1):
        s = raw.rstrip()
        if re.match(r"\s*(" + BT * 3 + r"|~~~)", s):
            in_code = not in_code
            flush_para()
            flush_bullets()
            continue
        if in_code:
            continue
        if "lint-text: allow" in s and s.strip().startswith("<!--"):
            continue
        text = strip_md_inline(s)
        caps_text = re.sub(r"\b[A-Z][A-Z0-9_\-]*\.(md|txt|json|exe|yml|yaml|toml|png|csv|html|lock|cer|key)\b", " ", text)
        caps_text = re.sub(r"%[A-Za-z]+%", " ", caps_text)
        caps_text = re.sub(r"\bREADME\b", " ", caps_text)  # the README file, named without .md
        caps_text = re.sub(r"\[![A-Z]+\]", " ", caps_text)  # GitHub alert markers such as [!WARNING]
        caps_text = re.sub(r"\S*[\\/]\S*", " ", caps_text)
        ck.check_caps(path, idx, caps_text)
        for m in re.finditer(r"(?<!!)\[[^\]]+\]\([^)]+\)", s):
            label = m.group(0)[1:m.group(0).index("]")].replace(BT, "")
            ck.check_banned_link(path, idx, label, True)
        if re.search(r"</?u>", s):
            ck.add(path, idx, "underline", "error", "underlined text (<u>) that is not a link")
        bm = re.match(r"\s*([-*+]|\d+[.)])\s+(.*)", s)
        if bm and not re.match(r"\s*[-*_]{3,}\s*$", s):
            flush_para()
            bullets.append([idx, bm.group(0)])
            ck.check_sentences(path, idx, strip_md_inline(bm.group(2)))
            continue
        if bullets and s.startswith(("  ", "\t")) and s.strip():
            bullets[-1][1] += " " + s.strip()
            ck.check_sentences(path, idx, text.strip())
            continue
        flush_bullets()
        if (not s.strip() or s.lstrip().startswith("|") or re.match(r"\s*(#{1,6}\s|>\s*$|---|\*\*\*|___|<)", s)):
            flush_para()
            if s.lstrip().startswith("|"):
                for cell in s.strip().strip("|").split("|"):
                    ck.check_sentences(path, idx, strip_md_inline(cell).strip())
            continue
        if s.lstrip().startswith(">"):
            text = text.lstrip().lstrip(">").strip()
        para.append((idx, text.strip()))
    flush_para()
    flush_bullets()


def check_text_size_setting(ck, root):
    src_dir = os.path.join(root, "src")
    found = False
    for dp, _, fns in os.walk(src_dir):
        for fn in fns:
            if fn.endswith(".rs"):
                with open(os.path.join(dp, fn), encoding="utf-8") as f:
                    _, code = scan_rust(f.read())
                if re.search(r"\bset_zoom_factor\s*\(", code) or re.search(r"\btext_scale\b", code):
                    found = True
    if not found:
        ck.add(os.path.join(root, "src"), 1, "text-size-adjustable", "error",
               "no text size setting found (expected set_zoom_factor or a text_scale setting)")


def load_acronyms(root):
    acr = set(DEFAULT_ACRONYMS.split())
    p = os.path.join(root, "tools", "lint_text_allow.txt")
    if os.path.exists(p):
        with open(p, encoding="utf-8") as f:
            for ln in f:
                ln = ln.split("#", 1)[0].strip()
                if ln:
                    acr.update(ln.split())
    return {a.upper() for a in acr}


def _strip_md_noise(text: str) -> str:
    """Drop badges/images/links markup so branding checks read plain words."""
    text = re.sub(r"!\[[^\]]*\]\([^)]*\)", " ", text)
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    text = re.sub(r"`[^`]*`", " ", text)
    text = re.sub(r"<[^>]+>", " ", text)
    return text


def readme_title_and_first_paragraph(text: str):
    """Return (title_line_no, title, first_para_line_no, first_para) from README.md."""
    lines = text.splitlines()
    title = ""
    title_ln = 1
    i = 0
    while i < len(lines):
        ln = lines[i].strip()
        if ln.startswith("# "):
            title = _strip_md_noise(ln[2:].strip())
            title_ln = i + 1
            i += 1
            break
        i += 1
    # First non-empty paragraph after the title (skip blank lines and HTML comments).
    para_lines = []
    para_ln = None
    while i < len(lines):
        raw = lines[i]
        s = raw.strip()
        if not s or s.startswith("<!--"):
            if para_lines:
                break
            i += 1
            continue
        if s.startswith("#"):
            break
        if para_ln is None:
            para_ln = i + 1
        para_lines.append(s)
        i += 1
        # Paragraph ends at blank line.
        if i < len(lines) and not lines[i].strip():
            break
    para = _strip_md_noise(" ".join(para_lines))
    return title_ln, title, para_ln or title_ln, para


def check_branding_surfaces(ck: Checker, root: str) -> None:
    """Fail if branding surfaces pitch the product as AI."""
    import json

    readme = os.path.join(root, "README.md")
    if os.path.exists(readme):
        with open(readme, encoding="utf-8") as f:
            text = f.read()
        title_ln, title, para_ln, para = readme_title_and_first_paragraph(text)
        if AI_WORD_RE.search(title):
            ck.add(readme, title_ln, "branding-ai", "error",
                   "README title must not use AI as branding; lead with the outcome")
        if AI_WORD_RE.search(para):
            ck.add(readme, para_ln, "branding-ai", "error",
                   "README first paragraph must not use AI as branding; put the optional "
                   "model line lower down")

    pkg = os.path.join(root, "vscode-extension", "package.json")
    if os.path.exists(pkg):
        try:
            with open(pkg, encoding="utf-8") as f:
                data = json.loads(f.read())
        except Exception as e:  # noqa: BLE001 — surface parse failures as lint
            ck.add(pkg, 1, "branding-ai", "error", f"could not parse package.json: {e}")
            data = {}
        for key in ("displayName", "description"):
            val = data.get(key) or ""
            if AI_WORD_RE.search(val):
                ck.add(pkg, 1, "branding-ai", "error",
                       f"vscode-extension package.json {key} must not use AI as branding")

    srv = os.path.join(root, "server.json")
    if os.path.exists(srv):
        try:
            with open(srv, encoding="utf-8") as f:
                data = json.loads(f.read())
        except Exception as e:  # noqa: BLE001
            ck.add(srv, 1, "branding-ai", "error", f"could not parse server.json: {e}")
            data = {}
        desc = data.get("description") or ""
        if AI_WORD_RE.search(desc):
            ck.add(srv, 1, "branding-ai", "error",
                   "server.json description must not use AI as branding")


def run(root):
    ck = Checker(root, load_acronyms(root))
    src_dir = os.path.join(root, "src")
    for dp, _, fns in os.walk(src_dir):
        for fn in sorted(fns):
            if fn.endswith(".rs"):
                check_rust_file(ck, os.path.join(dp, fn))
    for rel in ("docs/HELP.md", "README.md", "CHANGELOG.md"):
        p = os.path.join(root, rel)
        if os.path.exists(p):
            check_markdown(ck, p)
    check_text_size_setting(ck, root)
    check_branding_surfaces(ck, root)
    ck.findings.sort(key=lambda f: (f.path, f.line, f.rule, f.message))
    return ck.findings


def main(argv=None):
    ap = argparse.ArgumentParser(description="Procwell text style lint (docs/TEXT_STYLE.md)")
    ap.add_argument("--root", default=os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    ap.add_argument("--strict", action="store_true", help="treat warnings as errors")
    ap.add_argument("--list-rules", action="store_true")
    ap.add_argument("--summary", action="store_true", help="print counts per rule")
    a = ap.parse_args(argv)
    if a.list_rules:
        for k, v in RULES.items():
            print(f"{k}: {v}")
        return 0
    findings = run(os.path.abspath(a.root))
    for f in findings:
        print(f"{f.path}:{f.line}:{f.rule}: {f.severity}: {f.message}")
    errors = sum(1 for f in findings if f.severity == "error")
    warnings = len(findings) - errors
    if a.summary:
        c = Counter((f.rule, f.severity) for f in findings)
        for (rule, sev), n in sorted(c.items()):
            print(f"summary {rule} {sev}: {n}")
    print(f"lint_text: {errors} error(s), {warnings} warning(s)")
    if errors or (a.strict and warnings):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
