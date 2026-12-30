# SPDX-License-Identifier: AGPL-3.0-only
import unittest

from check_licenses import PROJECT, audit, choose


class Expressions(unittest.TestCase):
    def test_or_and_precedence(self):
        self.assertEqual(choose("Unlicense OR MIT AND ISC"), "MIT AND ISC")
        self.assertEqual(choose("MIT OR Apache-2.0 AND ISC"), "MIT")
        self.assertEqual(choose("(MIT OR Apache-2.0) AND Unicode-3.0"), "MIT AND Unicode-3.0")
        self.assertIsNone(choose("MIT AND (Unlicense OR LGPL-2.1-or-later)"))

    def test_recognized_alternatives(self):
        self.assertEqual(choose("MIT/Apache-2.0"), "MIT")
        self.assertEqual(choose("Apache-2.0 WITH LLVM-exception OR MIT"), "MIT")
        self.assertIsNone(choose("Apache-2.0 WITH LLVM-exception"))
        self.assertEqual(choose("MIT OR Apache-2.0 OR BSD-1-Clause"), "MIT")
        self.assertIsNone(choose("BSD-1-Clause"))

    def test_certificate_data_is_scoped(self):
        license_id = "CDLA-Permissive-2.0"
        self.assertEqual(choose(license_id, "webpki-roots"), license_id)
        self.assertIsNone(choose(license_id, "other"))

    def test_reject_unknown_and_malformed_even_in_unused_branches(self):
        for expr in (
            "", "NONE", "MIT OR LicenseRef-Proprietary", "MIT OR FooBar AND BSD-2-Clause",
            "MIT WITH Unknown", "(MIT", "MIT)", "MIT AND", "MIT OR", "MIT OR ()",
            "MIT Apache-2.0", "MIT OR AND MIT", "MIT; ISC", "MIT/Unknown",
        ):
            with self.subTest(expr=expr):
                self.assertIsNone(choose(expr))


class Metadata(unittest.TestCase):
    def setUp(self):
        self.data = {
            "workspace_members": ["root"],
            "packages": [
                {"id": name, "name": name, "version": "1", "license": value, "license_file": None}
                for name, value in (("root", PROJECT), ("direct", "MIT"), ("indirect", "ISC"))
            ],
            "resolve": {"nodes": [{"id": key} for key in ("root", "direct", "indirect")]},
        }

    def test_report_includes_transitive_dependencies_in_stable_order(self):
        expected = [("direct", "1", "MIT", "MIT"), ("indirect", "1", "ISC", "ISC"),
                    ("root", "1", PROJECT, PROJECT)]
        self.assertEqual(audit(self.data), expected)
        self.data["packages"].reverse()
        self.assertEqual(audit(self.data), expected)

    def test_reject_incomplete_graph(self):
        self.data["packages"].pop()
        with self.assertRaises(ValueError):
            audit(self.data)

    def test_reject_wrong_workspace_license_and_missing_or_custom_license(self):
        root, direct, indirect = self.data["packages"]
        root["license"] = "MIT"
        direct["license"] = None
        indirect["license_file"] = "LICENSE-CUSTOM"
        self.assertTrue(all(not row[-1] for row in audit(self.data)))


if __name__ == "__main__":
    unittest.main()
