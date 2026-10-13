import unittest
import tomllib
from pathlib import Path
from check_dependency_licenses import parse_tree, selection, FONT_EXPRESSION, BYAKKO_PACKAGES


class LicenseGateTests(unittest.TestCase):
    def test_alternative_does_not_select_gpl(self):
        self.assertEqual(selection("self_cell", "Apache-2.0 OR GPL-2.0-only"), "Apache-2.0")
        for expression in ("GPL-2.0-only", "MIT AND GPL-2.0-only", "", "New-License"):
            with self.assertRaises(ValueError):
                selection("example", expression)

    def test_asset_exception_is_package_specific(self):
        self.assertIn("font assets", selection("epaint_default_fonts", FONT_EXPRESSION))
        with self.assertRaises(ValueError):
            selection("some-code", FONT_EXPRESSION)

    def test_tree_deduplicates_and_fails_closed(self):
        rows = parse_tree("byakko v0.1.0 (C:\\project)|\nbyakko-core v0.1.0 (C:\\project\\crates\\byakko-core)|\nexample v1.0.0|MIT\nexample v1.0.0|MIT (*)\n")
        self.assertEqual(len(rows), 1)
        for text in ("", "not a package|MIT", "a v1|MIT\na v1|ISC"):
            with self.assertRaises(ValueError):
                parse_tree(text)

    def test_desktop_package_is_excluded_and_bsd_metadata_is_recognized(self):
        rows = parse_tree(
            "byakko-desktop v0.1.0 (C:\\project\\crates\\byakko-desktop)|\n"
            "tiny-skia v0.11.4|BSD-3-Clause\n"
            "arrayref v0.3.9|BSD-2-Clause\n"
        )
        self.assertEqual(
            [(row["name"], row["selected"]) for row in rows],
            [("arrayref", "BSD-2-Clause"), ("tiny-skia", "BSD-3-Clause")],
        )

    def test_cli_package_is_excluded(self):
        rows = parse_tree(
            "byakko-cli v0.1.0 (C:\\project\\crates\\byakko-cli)|\n"
            "byakko-core v0.1.0 (C:\\project\\crates\\byakko-core)|\n"
            "serde_json v1.0.0|MIT\n"
        )
        self.assertEqual(
            [(row["name"], row["selected"]) for row in rows],
            [("serde_json", "MIT")],
        )

    def test_protocol_and_web_are_owned_but_unknown_packages_still_fail_closed(self):
        rows = parse_tree(
            "byakko-protocol v0.1.0 (/project/crates/byakko-protocol)|GPL-3.0-or-later\n"
            "byakko-web v0.1.0 (/project/crates/byakko-web)|GPL-3.0-or-later\n"
            "serde v1.0.0|MIT OR Apache-2.0\n"
        )
        self.assertEqual([row["name"] for row in rows], ["serde"])
        with self.assertRaises(ValueError):
            parse_tree("byakko-external v1.0.0|GPL-3.0-or-later\n")

    def test_owned_packages_cover_current_workspace_manifests(self):
        root = Path(__file__).resolve().parent.parent
        manifest = tomllib.loads((root / "Cargo.toml").read_text())
        owned = {manifest["package"]["name"]}
        for member in manifest["workspace"]["members"]:
            package = tomllib.loads((root / member / "Cargo.toml").read_text())["package"]
            owned.add(package["name"])
        self.assertEqual(BYAKKO_PACKAGES, owned)


if __name__ == "__main__":
    unittest.main()
