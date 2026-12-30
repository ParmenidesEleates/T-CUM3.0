# SPDX-License-Identifier: AGPL-3.0-only
"""Control local de declaraciones SPDX de Cargo. No audita el contenido de los archivos."""

import json
from pathlib import Path
import subprocess
import sys


ROOT = Path(__file__).resolve().parents[1]
PROJECT = "AGPL-3.0-only"
ALLOWED = {
    PROJECT, "MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib",
    "Unicode-3.0",
}
# Alternativas conocidas. Solo se acepta la dependencia si hay otra vía permitida.
ALTERNATIVE_ONLY = {"Unlicense", "0BSD", "BSD-1-Clause", "BSL-1.0", "LGPL-2.1-or-later"}


def choose(expression: str, package: str = "") -> str | None:
    """Selecciona una vía permitida. Una expresión desconocida se bloquea completa."""
    # Cargo admitía estas declaraciones antes de adoptar SPDX.
    if expression in {"MIT/Apache-2.0", "Apache-2.0/MIT"}:
        expression = expression.replace("/", " OR ")
    tokens = expression.replace("(", " ( ").replace(")", " ) ").split()
    tokens.reverse()

    def atom() -> str | None:
        token = tokens.pop()
        if token == "(":
            result = alternatives()
            if tokens.pop() != ")":
                raise ValueError
            return result
        if token == "CDLA-Permissive-2.0" and package == "webpki-roots":
            return token  # Datos de certificados. Adjuntar el acuerdo al redistribuir.
        if token == "Apache-2.0" and tokens[-2:] == ["LLVM-exception", "WITH"]:
            del tokens[-2:]
            return None
        if token in ALTERNATIVE_ONLY:
            return None
        if token in ALLOWED:
            return token
        raise ValueError

    def conjunction() -> str | None:
        result = atom()
        while tokens and tokens[-1] == "AND":
            tokens.pop()
            other = atom()
            result = f"{result} AND {other}" if result and other else None
        return result

    def alternatives() -> str | None:
        result = conjunction()
        while tokens and tokens[-1] == "OR":
            tokens.pop()
            other = conjunction()  # Validar incluso las ramas descartadas.
            result = result or other
        return result

    try:
        selected = alternatives()
        return None if tokens else selected
    except (IndexError, ValueError, RecursionError):
        return None


def audit(data: dict) -> list[tuple[str, str, str, str]]:
    members = set(data["workspace_members"])
    packages = data["packages"]
    ids = {pkg["id"] for pkg in packages}
    resolved = {node["id"] for node in data["resolve"]["nodes"]}
    if not members or not members <= ids or ids != resolved:
        raise ValueError("El grafo de Cargo está incompleto")

    report = []
    for pkg in packages:
        license_id = pkg["license"] or ""
        selection = choose(license_id, pkg["name"])
        if pkg["license_file"] or (pkg["id"] in members and license_id != PROJECT):
            selection = None
        report.append((pkg["name"], pkg["version"], " ".join(license_id.split()), selection or ""))
    return sorted(report)


def main() -> int:
    try:
        raw = subprocess.check_output(
            ["cargo", "metadata", "--locked", "--format-version", "1", "--all-features"],
            cwd=ROOT,
        )
        rows = audit(json.loads(raw))
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError, TypeError) as exc:
        print(f"No se pudo verificar el grafo de Cargo. {exc}", file=sys.stderr)
        return 2

    print("paquete\tversion\tdeclaracion\tseleccion")
    blocked = 0
    for name, version, declared, selected in rows:
        print(name, version, declared or "-", selected or "REVISAR", sep="\t")
        if not selected:
            print(f"Revisar {name} {version} ({declared or 'sin SPDX'})", file=sys.stderr)
            blocked += 1
    print(f"{len(rows)} paquetes, {blocked} pendientes de revisión.", file=sys.stderr)
    return int(blocked != 0)


if __name__ == "__main__":
    sys.exit(main())
