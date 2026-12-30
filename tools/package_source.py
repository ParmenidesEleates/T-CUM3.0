# SPDX-License-Identifier: AGPL-3.0-only
"""Prepara fuentes locales para revisión. No realiza ninguna publicación."""

import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo


ROOT = Path(__file__).resolve().parents[1]
PATTERNS = (
    "Cargo.toml", "Cargo.lock", "LICENSE", "README.md", "assets/logo.png", "prueba.cmd",
    "iniciar.cmd", "tools/iniciar.ps1", "tools/respaldo.ps1", "PRIVACY.md", "TERMS.md", "SECURITY.md",
    "CONTRIBUTING.md", "CODE_OF_CONDUCT.md", ".gitignore", ".gitattributes",
    ".github/CODEOWNERS", ".github/PULL_REQUEST_TEMPLATE.md",
    ".github/ISSUE_TEMPLATE/*.yml", ".github/workflows/*.yml",
    "adapters/*/Cargo.toml", "adapters/**/*.rs", "crates/*/Cargo.toml",
    "crates/**/*.rs", "tools/*.py", "docs/*.md", "deploy/linux/*",
)


def add(archive: ZipFile, name: str, data: bytes) -> None:
    # Fecha fija y nombres relativos. El resultado no incluye las rutas del equipo.
    archive.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)


def package() -> Path:
    report = subprocess.check_output(
        [sys.executable, "-B", "tools/check_licenses.py"], cwd=ROOT
    )
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    version = manifest["workspace"]["package"]["version"]
    out = ROOT / "dist"
    out.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=out) as directory:
        staging = Path(directory)
        config = subprocess.check_output(
            ["cargo", "vendor", "--locked", "--offline", "--versioned-dirs",
             "--manifest-path", str(ROOT / "Cargo.toml"), "vendor"],
            cwd=staging, stderr=subprocess.PIPE,
        )
        sources = tomllib.loads(config.decode())["source"]
        if sources["vendored-sources"]["directory"] != "vendor":
            raise ValueError("Configuración de dependencias no portable")
        bundle = staging / "source.zip"
        with ZipFile(bundle, "w") as archive:
            for pattern in PATTERNS:
                for file in sorted(ROOT.glob(pattern)):
                    if file.resolve() != file:
                        raise ValueError(f"No se empaquetan enlaces: {file}")
                    add(archive, file.relative_to(ROOT).as_posix(), file.read_bytes())
            add(archive, ".cargo/config.toml", config)
            add(archive, "licencias.tsv", report)
            for file in sorted((staging / "vendor").rglob("*")):
                if file.is_file():
                    add(archive, file.relative_to(staging).as_posix(), file.read_bytes())

        with bundle.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        destination = out / f"T-CUM3.0-{version}-sources.zip"
        print(f"SHA-256 {digest}")
        bundle.replace(destination)
        return destination


if __name__ == "__main__":
    try:
        print(package())
    except subprocess.CalledProcessError as exc:
        if exc.stderr:
            sys.stderr.buffer.write(exc.stderr)
        sys.exit(exc.returncode)
