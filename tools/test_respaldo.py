# SPDX-License-Identifier: AGPL-3.0-only
"""Pruebas del acceso de Windows a las copias, con un bot simulado y claves ficticias."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
KEY = "0123456789abcdef" * 4
# Bot simulado. Anota junto al ejecutable lo que recibió y termina con el código pedido.
STUB = """
using System.Collections;
using System.IO;
using System.Text;
public class Stub {
    public static int Main(string[] args) {
        string dir = Path.GetDirectoryName(typeof(Stub).Assembly.Location);
        File.WriteAllText(Path.Combine(dir, "argumentos.txt"), string.Join("\\n", args), new UTF8Encoding(false));
        StringBuilder env = new StringBuilder();
        foreach (DictionaryEntry item in System.Environment.GetEnvironmentVariables())
            env.Append(item.Key + "=" + item.Value + "\\n");
        File.WriteAllText(Path.Combine(dir, "entorno.txt"), env.ToString(), new UTF8Encoding(false));
        string code = Path.Combine(dir, "codigo.txt");
        if (!File.Exists(code)) { System.Console.WriteLine("listo"); return 0; }
        System.Console.Error.WriteLine("fallo simulado");
        return int.Parse(File.ReadAllText(code));
    }
}
"""
FOREIGN = {
    "DISCORD_TOKEN": "token-ajeno",
    "DISCORD_GUILD_ID": "99",
    "DISCORD_PUBLIC_KEY": "publica-ajena",
    "BOT_DATA_KEY": "clave-ajena",
    "BOT_DATA_DIR": "carpeta-ajena",
    "BOT_SOURCE_URL": "fuente-ajena",
    "CREDENTIALS_DIRECTORY": "credenciales-ajenas",
}


def powershell(*args: str, cwd: Path, **env: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["powershell.exe", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", *args],
        cwd=cwd, env={**os.environ, **env}, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60,
    )


@unittest.skipUnless(os.name == "nt", "Requiere Windows")
class Backup(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        cls.stub = Path(directory.name) / "stub.exe"
        result = powershell(
            "-Command",
            "$ErrorActionPreference = 'Stop'; Add-Type -TypeDefinition $env:STUB"
            " -OutputType ConsoleApplication -OutputAssembly $env:STUB_EXE",
            cwd=Path(directory.name), STUB=STUB, STUB_EXE=str(cls.stub),
        )
        if result.returncode:
            raise RuntimeError(result.stdout)

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.base = Path(directory.name).resolve()
        self.project = self.base / "proyecto con espacios"
        self.release = self.project / "target/release"
        self.release.mkdir(parents=True)
        (self.project / "tools").mkdir()
        self.script = self.project / "tools/respaldo.ps1"
        shutil.copyfile(ROOT / "tools/respaldo.ps1", self.script)
        shutil.copyfile(self.stub, self.release / "bot-discord.exe")

    def run_script(self, *args: str, **env: str) -> subprocess.CompletedProcess:
        return powershell("-File", str(self.script), *args, cwd=self.base, **{**FOREIGN, **env})

    def received(self) -> list[str]:
        return (self.release / "argumentos.txt").read_text(encoding="utf-8").split("\n")

    def environment(self) -> dict[str, str]:
        lines = (self.release / "entorno.txt").read_text(encoding="utf-8").splitlines()
        return dict(line.split("=", 1) for line in lines)

    def assert_not_started(self, result: subprocess.CompletedProcess):
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertFalse((self.release / "argumentos.txt").exists(), result.stdout)

    def key_file(self, name="clave de prueba.xml", value=KEY) -> Path:
        path = self.base / name
        result = powershell(
            "-Command",
            "$ErrorActionPreference = 'Stop';"
            " $secret = ConvertTo-SecureString $env:FAKE -AsPlainText -Force;"
            " [PSCredential]::new('datos', $secret) | Export-Clixml -LiteralPath $env:FAKE_XML",
            cwd=self.base, FAKE=value, FAKE_XML=str(path),
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        return path

    def test_actions_follow_the_executable_contract(self):
        source, target = str(self.base / "datos de prueba"), str(self.base / "copia nueva")
        for action, options, expected in (
            ("crear", ("-Destino", target), ["backup", "create", "42", source, target]),
            ("verificar", (), ["backup", "verify", "42", source]),
            ("restaurar", ("-Destino", target), ["backup", "restore", "42", source, target]),
        ):
            with self.subTest(action=action):
                result = self.run_script(action, "-Servidor", "42", "-Origen", source, *options)
                self.assertEqual(result.returncode, 0, result.stdout)
                self.assertEqual(self.received(), expected)
                self.assertIn(b"listo", result.stdout)

    def test_paths_and_ids_arrive_unchanged(self):
        guild = str(2**64 - 1)
        for name in ("con espacios\\", "año & [uno] $HOME 'x' %TEMP%", "sin-espacios\\"):
            with self.subTest(name=name):
                source = f"{self.base}\\{name}"
                result = self.run_script("verificar", "-Servidor", guild, "-Origen", source)
                self.assertEqual(result.returncode, 0, result.stdout)
                self.assertEqual(self.received(), ["backup", "verify", guild, source])

    def test_relative_paths_follow_the_powershell_location(self):
        # Set-Location no cambia el directorio del proceso. El hijo recibe la ruta absoluta.
        (self.base / "otra carpeta").mkdir()
        result = powershell(
            "-Command",
            "Set-Location -LiteralPath 'otra carpeta';"
            " & $env:SCRIPT crear -Servidor 42 -Origen datos -Destino '..\\copia nueva'; exit $LASTEXITCODE",
            cwd=self.base, SCRIPT=str(self.script),
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(
            self.received()[3:],
            [str(self.base / "otra carpeta" / "datos"), str(self.base / "copia nueva")],
        )

    def test_child_does_not_inherit_the_user_environment(self):
        result = self.run_script("verificar", "-Servidor", "42", "-Origen", "copia")
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual({name.upper() for name in self.environment()}, {"SYSTEMROOT"})

    def test_key_reaches_only_the_child(self):
        path = self.key_file()
        before = path.read_bytes()
        files = sorted(self.base.rglob("*"))
        result = powershell(
            "-Command",
            "& $env:SCRIPT verificar -Servidor 42 -Origen copia -ClaveXml $env:FAKE_XML;"
            " if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE };"
            " foreach ($name in $env:NAMES -split ',') { $name + '=' + [Environment]::GetEnvironmentVariable($name) }",
            cwd=self.base, SCRIPT=str(self.script), FAKE_XML=str(path), NAMES=",".join(FOREIGN), **FOREIGN,
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        environment = self.environment()
        self.assertEqual(environment.pop("BOT_DATA_KEY"), KEY)
        self.assertEqual({name.upper() for name in environment}, {"SYSTEMROOT"})
        self.assertNotIn(KEY, " ".join(self.received()))
        self.assertNotIn(KEY.encode(), result.stdout)
        for name, value in FOREIGN.items():
            self.assertIn(f"{name}={value}".encode(), result.stdout)
        self.assertEqual(path.read_bytes(), before)
        created = {item.name for item in set(self.base.rglob("*")) - set(files)}
        self.assertEqual(created, {"argumentos.txt", "entorno.txt"})

    def test_unusable_key_files_stop_before_the_executable(self):
        plain = self.base / "texto.xml"
        plain.write_text("contenido-privado")
        other = self.base / "otro-tipo.xml"
        result = powershell(
            "-Command", "'contenido-privado' | Export-Clixml -LiteralPath $env:FAKE_XML",
            cwd=self.base, FAKE_XML=str(other),
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        for path in (
            plain, other, self.key_file("token.xml", "contenido-privado"),
            self.key_file("salto.xml", KEY + "\n"), self.base / "ausente.xml", self.base, "",
        ):
            with self.subTest(path=path):
                result = self.run_script(
                    "verificar", "-Servidor", "42", "-Origen", "copia", "-ClaveXml", str(path))
                self.assert_not_started(result)
                self.assertNotIn(b"contenido-privado", result.stdout)
                self.assertNotIn(KEY.encode(), result.stdout)

    def test_invalid_requests_stop_before_the_executable(self):
        origin, target = ("-Origen", "datos"), ("-Destino", "copia")
        requests = [
            ("crear", "-Servidor", guild, *origin, *target)
            for guild in ("", "0", "042", "+42", "-1", "4 2", "abc", "\u0664\u0662", str(2**64))
        ]
        requests += [
            ("-Servidor", "42", *origin, *target),
            ("borrar", "-Servidor", "42", *origin, *target),
            ("crear", *origin, *target),
            ("crear", "-Servidor", "42", *target),
            ("crear", "-Servidor", "42", *origin),
            ("restaurar", "-Servidor", "42", *origin),
            ("restaurar", "-Servidor", "42", *origin, "-Destino", " "),
            ("verificar", "-Servidor", "42", *origin, *target),
            ("verificar", "-Servidor", "42", "-Origen", "HKCU:\\Software"),
            ("verificar", "-Servidor", "42", *origin, "-Forzar"),
            ("verificar", "-Servidor", "42", *origin, "sobrante"),
        ]
        for request in requests:
            with self.subTest(request=request):
                self.assert_not_started(self.run_script(*request))

    def test_failure_code_and_message_are_preserved(self):
        for code in (1, 2, 7):
            with self.subTest(code=code):
                (self.release / "codigo.txt").write_text(str(code))
                result = self.run_script("verificar", "-Servidor", "42", "-Origen", "copia")
                self.assertEqual(result.returncode, code, result.stdout)
                self.assertIn(b"fallo simulado", result.stdout)

    def test_missing_or_damaged_executable_is_an_error(self):
        binary = self.release / "bot-discord.exe"
        binary.write_bytes(b"no es un ejecutable")
        request = ("verificar", "-Servidor", "42", "-Origen", "copia")
        self.assertEqual(self.run_script(*request).returncode, 1)
        binary.unlink()
        result = self.run_script(*request)
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn(b"cargo build", result.stdout)


if __name__ == "__main__":
    unittest.main()
