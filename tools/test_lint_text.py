#!/usr/bin/env python3
"""Unit tests for tools/lint_text.py.  Run: python3 -m unittest tools/test_lint_text.py  (or python3 tools/test_lint_text.py)"""
from __future__ import annotations

import os
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lint_text  # noqa: E402

ZOOM = "fn z(ctx: &egui::Context) { ctx.set_zoom_factor(1.0); }\n"


def make_root(files: dict) -> str:
    root = tempfile.mkdtemp(prefix="lint-text-")
    os.makedirs(os.path.join(root, "src"))
    os.makedirs(os.path.join(root, "docs"))
    files = dict(files)
    files.setdefault("src/zoom.rs", ZOOM)
    for rel, text in files.items():
        p = os.path.join(root, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)
    return root


def rules(root, severity=None):
    return [(f.rule, f.severity) for f in lint_text.run(root) if severity is None or f.severity == severity]


def count(root, rule, severity=None):
    return sum(1 for r, s in rules(root) if r == rule and (severity is None or s == severity))


class LintTextTests(unittest.TestCase):
    def test_clean_project_has_no_findings(self):
        root = make_root({"src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("Hello there"); }\n'})
        self.assertEqual(lint_text.run(root), [])

    def test_all_caps_label_is_an_error(self):
        root = make_root({"src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("MONITOR"); }\n'})
        self.assertEqual(count(root, "all-caps", "error"), 1)

    def test_acronyms_are_allowed(self):
        root = make_root({"src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("CPU and RAM, JSON, PID"); }\n'})
        self.assertEqual(count(root, "all-caps"), 0)

    def test_short_caps_words_are_ignored(self):
        root = make_root({"src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("AI PC"); }\n'})
        self.assertEqual(count(root, "all-caps"), 0)

    def test_allow_file_extends_acronyms(self):
        root = make_root({
            "src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("WIDGET"); }\n',
            "tools/lint_text_allow.txt": "# comment\nWIDGET\n",
        })
        self.assertEqual(count(root, "all-caps"), 0)

    def test_non_ui_strings_are_not_checked(self):
        root = make_root({"src/a.rs": 'fn k() -> &\'static str { "HKEY_LOCAL_MACHINE" }\nfn e() { let _ = std::env::var("USERPROFILE"); }\n'})
        self.assertEqual(count(root, "all-caps"), 0)

    def test_sidebar_group_titles(self):
        root = make_root({"src/main.rs": 'fn nav() { let groups = [("MANAGE", vec![1])]; }\n'})
        self.assertEqual(count(root, "all-caps"), 1)

    def test_cfg_test_module_declaration_does_not_hide_code(self):
        root = make_root({"src/main.rs": '#[cfg(test)]\nmod bench_tests;\nfn ui(ui: &mut Ui) { ui.label("MONITOR"); }\n'})
        self.assertEqual(count(root, "all-caps"), 1)

    def test_code_inside_cfg_test_module_is_skipped(self):
        root = make_root({"src/a.rs": '#[cfg(test)]\nmod tests {\n fn t(ui: &mut Ui) { ui.label("MONITOR"); }\n}\n'})
        self.assertEqual(count(root, "all-caps"), 0)

    def test_uppercase_transform_on_displayed_text(self):
        root = make_root({"src/a.rs": 'fn h(ui: &mut Ui, t: &str) { ui.label(RichText::new(t.to_uppercase())); }\n'})
        self.assertEqual(count(root, "all-caps-transform", "error"), 1)

    def test_uppercase_for_comparison_is_fine(self):
        root = make_root({"src/a.rs": 'fn c(a: &str) -> String { a.to_uppercase() }\n'})
        self.assertEqual(count(root, "all-caps-transform"), 0)

    def test_banned_link_text(self):
        root = make_root({
            "src/a.rs": 'fn d(ui: &mut Ui, open: &mut bool) { theme::disclosure(ui, open, "Read more"); }\n',
            "README.md": "See [click here](https://example.com/x).\n",
        })
        self.assertEqual(count(root, "link-text", "error"), 2)

    def test_descriptive_link_text_is_fine(self):
        root = make_root({"README.md": "See the [Procwell help guide](docs/HELP.md).\n"})
        self.assertEqual(count(root, "link-text"), 0)

    def test_sentence_length_warning_and_error(self):
        w = " ".join(["word"] * 30) + "."
        e = " ".join(["word"] * 45) + "."
        root = make_root({"docs/HELP.md": w + "\n\n" + e + "\n"})
        self.assertEqual(count(root, "sentence-length", "warning"), 1)
        self.assertEqual(count(root, "sentence-length", "error"), 1)

    def test_paragraph_over_six_sentences(self):
        root = make_root({"docs/HELP.md": "One here. " * 7 + "\n"})
        self.assertEqual(count(root, "paragraph-length", "error"), 1)
        root = make_root({"docs/HELP.md": "One here. " * 6 + "\n"})
        self.assertEqual(count(root, "paragraph-length"), 0)

    def test_bullet_rules(self):
        md = "- lower start\n- Ends with a period.\n- No period here\n- " + "X" + "x" * 170 + "\n"
        root = make_root({"docs/HELP.md": md})
        self.assertEqual(count(root, "bullet-capital", "error"), 1)
        self.assertEqual(count(root, "bullet-punctuation", "warning"), 1)
        self.assertEqual(count(root, "bullet-length", "warning"), 1)

    def test_consistent_bullets_pass(self):
        root = make_root({"docs/HELP.md": "- First item\n- Second item\n"})
        self.assertEqual(count(root, "bullet-punctuation"), 0)
        self.assertEqual(count(root, "bullet-capital"), 0)

    def test_underline_only_on_links(self):
        root = make_root({"src/a.rs": 'fn u(ui: &mut Ui) { ui.label(RichText::new("Note").underline()); }\n'})
        self.assertEqual(count(root, "underline", "error"), 1)
        root = make_root({"src/a.rs": 'fn u(ui: &mut Ui) { ui.hyperlink_to(RichText::new("Help guide").underline(), "x"); }\n'})
        self.assertEqual(count(root, "underline"), 0)

    def test_italics_warning(self):
        src = 'fn i(ui: &mut Ui) {\n' + ' ui.label(RichText::new("a").italics());\n' * 4 + '}\n'
        root = make_root({"src/a.rs": src})
        self.assertEqual(count(root, "italics", "warning"), 1)

    def test_font_sizes(self):
        root = make_root({"src/theme.rs": (
            "fn t(s: &mut Style) {\n"
            " s.text_styles.insert(TextStyle::Body, f(13.0));\n"
            " let a = FontId::proportional(10.5);\n"
            " let b = FontId::proportional(44.0);\n"
            " let c = FontId::new((r * 0.3).clamp(10.0, 14.0), fam);\n"
            "}\n"
        )})
        self.assertEqual(count(root, "font-size", "error"), 4)

    def test_body_size_in_range_passes(self):
        root = make_root({"src/theme.rs": "fn t(s: &mut Style) { s.text_styles.insert(TextStyle::Body, f(14.5)); }\n"})
        self.assertEqual(count(root, "font-size"), 0)

    def test_decorative_font(self):
        root = make_root({"src/theme.rs": 'fn f() { let x = FontFamily::Name("comic-sans".into()); }\n'})
        self.assertEqual(count(root, "font-family", "error"), 1)

    def test_missing_text_size_setting(self):
        root = make_root({"src/zoom.rs": "fn nothing() {}\n"})
        self.assertEqual(count(root, "text-size-adjustable", "error"), 1)

    def test_inline_allow_same_and_previous_line(self):
        root = make_root({"src/a.rs": (
            'fn ui(ui: &mut Ui) {\n'
            ' ui.label("MONITOR"); // lint-text: allow all-caps -- reason\n'
            ' // lint-text: allow all-caps\n'
            ' ui.label("MANAGE");\n'
            ' ui.label("TOOLS");\n'
            '}\n'
        )})
        self.assertEqual(count(root, "all-caps"), 1)

    def test_markdown_code_is_ignored(self):
        md = "Run " + lint_text.BT + "SOMECOMMAND" + lint_text.BT + " now.\n\n" + lint_text.BT * 3 + "\nBLOCK CAPS\n" + lint_text.BT * 3 + "\n"
        root = make_root({"README.md": md})
        self.assertEqual(count(root, "all-caps"), 0)

    def test_exit_codes(self):
        script = os.path.join(os.path.dirname(os.path.abspath(__file__)), "lint_text.py")
        warn = make_root({"docs/HELP.md": " ".join(["word"] * 30) + ".\n"})
        err = make_root({"src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("MONITOR"); }\n'})
        run = lambda root, *a: subprocess.run([sys.executable, script, "--root", root, *a], capture_output=True, text=True)
        r = run(warn)
        self.assertEqual(r.returncode, 0)
        self.assertIn("docs/HELP.md:1:sentence-length: warning", r.stdout)
        self.assertEqual(run(warn, "--strict").returncode, 1)
        r = run(err)
        self.assertEqual(r.returncode, 1)
        self.assertIn("src/a.rs:1:all-caps: error", r.stdout)

    def test_branding_ai_readme_title_and_first_paragraph(self):
        bad = make_root({
            "README.md": "# Procwell AI Manager\n\nAn AI desktop app for your PC.\n\nLater AI is fine here.\n",
            "src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("Hello"); }\n',
        })
        self.assertGreaterEqual(count(bad, "branding-ai", "error"), 2)
        good = make_root({
            "README.md": (
                "# Procwell\n\n"
                "Know exactly what is running on your PC, and fix it safely.\n\n"
                "Chat is optional. It uses a model you choose.\n"
            ),
            "src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("Hello"); }\n',
        })
        self.assertEqual(count(good, "branding-ai"), 0)

    def test_branding_ai_extension_and_server_description(self):
        bad = make_root({
            "README.md": "# Procwell\n\nOutcome first copy here.\n",
            "vscode-extension/package.json": (
                '{"displayName":"Procwell AI","description":"Other AI tools ask about your PC.","version":"0.0.1"}\n'
            ),
            "server.json": '{"description":"Read-only view of your Windows PC for AI assistants.","version":"0.0.1"}\n',
            "src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("Hello"); }\n',
        })
        self.assertEqual(count(bad, "branding-ai", "error"), 3)
        good = make_root({
            "README.md": "# Procwell\n\nOutcome first copy here.\n",
            "vscode-extension/package.json": (
                '{"displayName":"Procwell","description":"See what is using your Windows PC in VS Code.","version":"0.0.1"}\n'
            ),
            "server.json": (
                '{"description":"Read-only view of your Windows PC for assistants: processes and status.","version":"0.0.1"}\n'
            ),
            "src/a.rs": 'fn ui(ui: &mut Ui) { ui.label("Hello"); }\n',
        })
        self.assertEqual(count(good, "branding-ai"), 0)


if __name__ == "__main__":
    unittest.main()
