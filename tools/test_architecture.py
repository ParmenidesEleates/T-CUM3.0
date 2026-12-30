# SPDX-License-Identifier: AGPL-3.0-only
"""Control de la dirección de dependencias, incluidas las opcionales y de prueba."""

import json
from pathlib import Path
import subprocess
import unittest


class Architecture(unittest.TestCase):
    def test_platform_boundaries(self):
        data = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--no-deps", "--locked", "--offline", "--format-version", "1"],
            cwd=Path(__file__).resolve().parents[1],
        ))
        packages = {p["name"]: {d["name"] for d in p["dependencies"]}
                    for p in data["packages"]}
        self.assertEqual(packages["bot-core"], set())
        self.assertEqual(packages["bot-application"], {"bot-core"})
        self.assertEqual(packages["bot-local"], {"bot-application"})
        for name, deps in packages.items():
            if name not in {"bot-core", "bot-application"}:
                with self.subTest(adapter=name):
                    self.assertEqual(deps.intersection(packages), {"bot-application"})
