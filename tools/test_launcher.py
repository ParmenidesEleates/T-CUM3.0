# SPDX-License-Identifier: AGPL-3.0-only
"""El lanzador debe abrir con la política de scripts predeterminada de Windows."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]


@unittest.skipUnless(os.name == "nt", "Requiere Windows")
class Launcher(unittest.TestCase):
    def test_starts_under_restricted_execution_policy(self):
        with tempfile.TemporaryDirectory() as directory:
            copy = Path(directory)
            (copy / "tools").mkdir()
            for name in ("iniciar.cmd", "tools/iniciar.ps1"):
                shutil.copyfile(ROOT / name, copy / name)
            result = subprocess.run(
                ["cmd.exe", "/d", "/c", r".\iniciar.cmd"],
                cwd=copy,
                env={**os.environ, "PSExecutionPolicyPreference": "Restricted"},
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                timeout=30,
            )
        # Sin ejecutable compilado, el script se detiene antes de pedir credenciales.
        self.assertIn(b"Primero ejecuta", result.stdout)
        self.assertEqual(result.returncode, 1)


if __name__ == "__main__":
    unittest.main()
