import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCRIPT_PATH = ROOT / "scripts" / "check-repo-invariants.py"
SPEC = importlib.util.spec_from_file_location("check_repo_invariants", SCRIPT_PATH)
assert SPEC is not None and SPEC.loader is not None
invariants = importlib.util.module_from_spec(SPEC)
sys.modules["check_repo_invariants"] = invariants
SPEC.loader.exec_module(invariants)


class RepoInvariantsTests(unittest.TestCase):
    def test_private_asset_patterns(self) -> None:
        clean = {
            "src/lib.rs",
            "assets/examples/nanting-villa.openarchi.json",
            "docs/architecture.md",
        }
        self.assertEqual(invariants.check_private_assets(ROOT, paths=clean), [])

        dirty = {
            "\u5e72\u6821\u4f53\u91cf.openarchi.json",
            "OpenArchi-\u5357\u5ead\u4e4b\u5bb6\u6301\u7eed\u6df1\u5316\u9879\u76ee/model.json",
            ".smoke-desktop.png",
            "OpenArchi-阶段总结-20261206.md",
            "docs/development/intelligent-design-foundation/RUN.md",
        }
        issues = invariants.check_private_assets(ROOT, paths=dirty)
        self.assertEqual(len(issues), 5)

    def test_dropdown_glyph_allowlist_and_violation(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / "src" / "app"
            app.mkdir(parents=True)
            (app / "layers_ui.rs").write_text(
                'let s = match sort { LayerSort::NameDesc => format!("{} ▼", name) };\n',
                encoding="utf-8",
            )
            self.assertEqual(invariants.check_dropdown_glyphs(root), [])

            (app / "toolbar.rs").write_text(
                'ui.button("Menu ▾");\n',
                encoding="utf-8",
            )
            issues = invariants.check_dropdown_glyphs(root)
            self.assertEqual(len(issues), 1)
            self.assertIn("src/app/toolbar.rs:1", issues[0])

    def test_max_path_temp_file_guard(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "src"
            src.mkdir()
            (src / "good.rs").write_text(
                'let p = dir.join(format!(".oa-{}.tmp", &request_id[..12]));\n',
                encoding="utf-8",
            )
            self.assertEqual(invariants.check_max_path_temp_files(root), [])

            (src / "bad.rs").write_text(
                'let p = dir.join(format!(".oa-{}.tmp", request_id));\n',
                encoding="utf-8",
            )
            issues = invariants.check_max_path_temp_files(root)
            self.assertEqual(len(issues), 1)
            self.assertIn("src/bad.rs:1", issues[0])

    def test_markdown_link_and_repo_path_drift(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "src" / "app").mkdir(parents=True)
            (root / "src" / "app" / "mod.rs").write_text("", encoding="utf-8")
            (root / "AGENTS.md").write_text(
                "See `src/app/mod.rs` and [missing](docs/missing.md) and `src/app.rs`.\n",
                encoding="utf-8",
            )
            issues = invariants.check_markdown_links(root)
            self.assertEqual(len(issues), 2)
            self.assertTrue(any("docs/missing.md" in i for i in issues))
            self.assertTrue(any("src/app.rs" in i for i in issues))

    def test_live_repository_passes_all_invariants(self) -> None:
        self.assertEqual(invariants.run_all(ROOT), [])


if __name__ == "__main__":
    unittest.main()
