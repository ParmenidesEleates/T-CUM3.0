# SPDX-License-Identifier: AGPL-3.0-only
"""Pruebas del lanzador de Windows con copias temporales y un bot simulado."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
# Bot simulado. Anota cada modo y falla la primera vez que se ejecuta "run".
STUB = """
using System.IO;
public class Stub {
    public static int Main(string[] args) {
        string log = Path.Combine(Directory.GetCurrentDirectory(), "modos.txt");
        bool first = !File.Exists(log) || !File.ReadAllText(log).Contains("run");
        File.AppendAllText(log, args[0] + "\\n");
        File.WriteAllText("datos.txt", System.Environment.GetEnvironmentVariable("BOT_DATA_DIR"));
        File.WriteAllText("clave.txt", System.Environment.GetEnvironmentVariable("BOT_DATA_KEY"));
        return args[0] == "run" && first ? 1 : 0;
    }
}
"""
SETUP = """
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition $env:STUB -OutputType ConsoleApplication `
    -OutputAssembly (Join-Path $PWD 'target\\release\\bot-discord.exe')
$secret = ConvertTo-SecureString 'token-falso' -AsPlainText -Force
[PSCredential]::new('42', $secret) | Export-Clixml (Join-Path $PWD '.local\\discord.credential.xml')
"""


def launch(copy: Path, *args: str) -> subprocess.CompletedProcess:
    process = subprocess.Popen(
        ["cmd.exe", "/d", "/c", r".\iniciar.cmd", *args],
        cwd=copy,
        env={**os.environ, "PSExecutionPolicyPreference": "Restricted"},
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    try:
        output, _ = process.communicate(timeout=15)
    except subprocess.TimeoutExpired:
        # La entrada oculta lee la consola. Cerrar también el PowerShell hijo.
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(process.pid)], capture_output=True)
        output, _ = process.communicate(timeout=5)
    return subprocess.CompletedProcess(args, process.returncode, output)


@unittest.skipUnless(os.name == "nt", "Requiere Windows")
class Launcher(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.copy = Path(directory.name)
        (self.copy / "tools").mkdir()
        for name in ("iniciar.cmd", "tools/iniciar.ps1"):
            shutil.copyfile(ROOT / name, self.copy / name)

    def install_stub(self):
        (self.copy / "target/release").mkdir(parents=True)
        (self.copy / ".local").mkdir()
        subprocess.run(
            ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command", SETUP],
            cwd=self.copy, env={**os.environ, "STUB": STUB}, check=True, timeout=30,
        )

    def test_starts_under_restricted_execution_policy(self):
        result = launch(self.copy)
        # Sin ejecutable compilado, el script se detiene antes de pedir credenciales.
        self.assertIn(b"Primero ejecuta", result.stdout)
        self.assertEqual(result.returncode, 1)

    def test_automatic_start_retries_after_a_failure(self):
        self.install_stub()
        result = launch(self.copy, "-Automatico")
        self.assertEqual(result.returncode, 0, result.stdout)
        modes = (self.copy / "modos.txt").read_text().split()
        self.assertEqual(modes, ["check", "run", "run"])
        data = Path((self.copy / "datos.txt").read_text(encoding="utf-8"))
        self.assertTrue(data.samefile(self.copy / ".local"))

    def test_birthday_key_is_random_protected_and_kept(self):
        self.install_stub()
        launch(self.copy, "-Automatico")
        key = (self.copy / "clave.txt").read_text()
        self.assertRegex(key, r"\A[0-9a-f]{64}\Z")
        self.assertGreater(len(set(key)), 4)
        stored = self.copy / ".local/datos.credential.xml"
        self.assertNotIn(key.encode(), stored.read_bytes().replace(b"\0", b""))
        launch(self.copy, "-Automatico")
        self.assertEqual((self.copy / "clave.txt").read_text(), key)
        # Una clave ilegible no se reemplaza, porque se perderían las fechas.
        stored.write_text("otra cosa")
        (self.copy / "modos.txt").unlink()
        result = launch(self.copy, "-Automatico")
        self.assertIn(b"No se pudo abrir la clave", result.stdout)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(stored.read_text(), "otra cosa")
        self.assertFalse((self.copy / "modos.txt").exists())

    def test_automatic_start_never_asks_for_credentials(self):
        self.install_stub()
        (self.copy / ".local/discord.credential.xml").unlink()
        for option in ("-Automatico", "-ActivarInicio"):
            with self.subTest(option=option):
                result = launch(self.copy, option)
                self.assertIn(b"Primero guarda la credencial", result.stdout)
                self.assertEqual(result.returncode, 1)
        self.assertFalse((self.copy / "modos.txt").exists())


if __name__ == "__main__":
    unittest.main()
