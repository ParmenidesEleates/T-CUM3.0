# SPDX-License-Identifier: AGPL-3.0-only
"""Pruebas del lanzador de Windows con copias temporales y un bot simulado."""

import hashlib
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest


ROOT = Path(__file__).resolve().parents[1]
# Bot simulado. Anota cada modo y falla la primera vez que se ejecuta "run".
STUB = """
using System.IO;
public class Stub {
    public static int Main(string[] args) {
        if (args[0] == "--version") {
            System.Console.WriteLine(System.Environment.GetEnvironmentVariable("STUB_VERSION") ?? "0.5.0");
            return 0;
        }
        if (System.Environment.GetEnvironmentVariable("DISCORD_PUBLIC_KEY") != null ||
            System.Environment.GetEnvironmentVariable("CREDENTIALS_DIRECTORY") != null) return 2;
        string log = Path.Combine(Directory.GetCurrentDirectory(), "modos.txt");
        bool first = !File.Exists(log) || !File.ReadAllText(log).Contains("run");
        File.AppendAllText(log, args[0] + "\\n");
        File.WriteAllText("fuente.txt", System.Environment.GetEnvironmentVariable("BOT_SOURCE_URL"));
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


def launch(copy: Path, *args: str, version="0.5.0") -> subprocess.CompletedProcess:
    env = {**os.environ, "PSExecutionPolicyPreference": "Restricted", "STUB_VERSION": version}
    env.update(DISCORD_PUBLIC_KEY="otra-instancia", CREDENTIALS_DIRECTORY="otro-servicio")
    for name in ("DISCORD_TOKEN", "DISCORD_GUILD_ID", "BOT_DATA_KEY", "BOT_SOURCE_URL"):
        env.pop(name, None)
    process = subprocess.Popen(
        ["cmd.exe", "/d", "/c", r".\iniciar.cmd", *args],
        cwd=copy,
        env=env,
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

    def legacy_file(self):
        binary = self.copy / "target/release/bot-discord.exe"
        digest = hashlib.sha256(binary.read_bytes()).hexdigest().upper()
        records = binary.parent / "fuentes"
        records.mkdir(exist_ok=True)
        return records / f"{digest}.version"

    def test_source_preview_uses_only_the_matching_binary(self):
        self.install_stub()
        (self.copy / ".local/discord.credential.xml").unlink()
        record = self.legacy_file()
        record.write_text("0.4.0")
        for version in ("0.4.0", "0.5.0"):
            result = launch(self.copy, "-MostrarFuente")
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertEqual(
                result.stdout.decode().strip(),
                f"https://github.com/ParmenidesEleates/T-CUM3.0/releases/download/"
                f"v{version}/T-CUM3.0-{version}-sources.zip",
            )
            if version == "0.4.0":
                record.rename(record.with_name("0" * 64 + ".version"))
        self.assertFalse((self.copy / "modos.txt").exists())
        self.assertFalse((self.copy / ".local/datos.credential.xml").exists())

    def test_rejects_unpublished_or_invalid_sources_before_start(self):
        self.install_stub()
        for version in ("0.5.0-dev", "0.4.0/other", "0.5.0\n0.4.0", ""):
            with self.subTest(version=version):
                result = launch(self.copy, "-Automatico", version=version)
                self.assertEqual(result.returncode, 1, result.stdout)
        self.legacy_file().write_text("0.3.0/other")
        result = launch(self.copy, "-Automatico")
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertFalse((self.copy / "modos.txt").exists())
        self.assertFalse((self.copy / ".local/datos.credential.xml").exists())

    def test_legacy_start_does_not_access_birthday_key(self):
        self.install_stub()
        self.legacy_file().write_text("0.3.0")
        result = launch(self.copy, "-Automatico", version="unsupported")
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.copy / "modos.txt").read_text().split(), ["check", "run", "run"])
        self.assertTrue((self.copy / "fuente.txt").read_text().endswith("/v0.3.0/T-CUM3.0-0.3.0-sources.zip"))
        self.assertFalse((self.copy / ".local/datos.credential.xml").exists())

    def test_manual_registration_preserves_dates_when_the_key_is_missing(self):
        self.install_stub()
        self.legacy_file().write_text("0.4.0")
        vault = self.copy / ".local/cumples-42.bin"
        vault.write_bytes(b"datos de prueba")
        # El bot simulado falla al primer run. Se comprueba la secuencia completa.
        result = launch(self.copy)
        self.assertIn(b"No se creo otra clave", b" ".join(result.stdout.split()))
        self.assertEqual((self.copy / "modos.txt").read_text().split(), ["check", "register", "run"])
        self.assertTrue((self.copy / "fuente.txt").read_text().endswith("/v0.4.0/T-CUM3.0-0.4.0-sources.zip"))
        self.assertEqual(vault.read_bytes(), b"datos de prueba")
        self.assertFalse((self.copy / ".local/datos.credential.xml").exists())

    def test_missing_key_is_not_replaced_when_other_encrypted_data_exists(self):
        self.install_stub()
        # Cada archivo cifrado alcanza por si solo.
        for name in ("soporte", "accesos", "historial", "revisiones", "sanciones", "contencion", "ingreso", "comunidad", "atencion"):
            data = self.copy / f".local/{name}-42.bin"
            data.write_bytes(b"datos ficticios")
            result = launch(self.copy, "-Automatico")
            self.assertEqual(result.returncode, 0, result.stdout)
            self.assertIn(b"No se creo otra clave", b" ".join(result.stdout.split()), name)
            self.assertEqual(data.read_bytes(), b"datos ficticios")
            data.unlink()
        self.assertFalse((self.copy / ".local/datos.credential.xml").exists())
        self.assertFalse((self.copy / "clave.txt").read_text())

    def test_retry_stops_if_the_binary_changes(self):
        self.install_stub()
        modes = self.copy / "modos.txt"
        binary = self.copy / "target/release/bot-discord.exe"
        with ThreadPoolExecutor(max_workers=1) as executor:
            process = executor.submit(launch, self.copy, "-Automatico")
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                try:
                    if modes.exists() and "run" in modes.read_text():
                        with binary.open("ab") as stream:
                            stream.write(b"otra version")
                        break
                except PermissionError:
                    pass  # Windows puede mantener el ejecutable abierto hasta que termine.
                time.sleep(0.05)
            result = process.result()
        self.assertIn(b"El ejecutable cambio", result.stdout)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(modes.read_text().split(), ["check", "run"])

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
        self.assertTrue((self.copy / "fuente.txt").read_text().endswith("/v0.5.0/T-CUM3.0-0.5.0-sources.zip"))
        data = Path((self.copy / "datos.txt").read_text(encoding="utf-8"))
        self.assertTrue(data.samefile(self.copy / ".local"))

    def test_birthday_key_is_random_protected_and_kept(self):
        self.install_stub()
        self.legacy_file().write_text("0.4.0")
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
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(stored.read_text(), "otra cosa")
        self.assertEqual((self.copy / "modos.txt").read_text().split(), ["check", "run", "run"])
        self.assertEqual((self.copy / "clave.txt").read_text(), "")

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
