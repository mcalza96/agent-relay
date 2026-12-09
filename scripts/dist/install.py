#!/usr/bin/env python3
"""Instala entradas de proyecto: puntero, plugins, enganches, presets, anclas.

Puente RUST-92B-INSTALL: las entradas y la decisión viven en el binario `relay`
(`relay dist install`, crate `relay-dist`, ops `dist.entries`, `dist.install`,
`dist.fija_modo` y `dist.preset`); este módulo conserva el CLI y los nombres que
sus llamadores usan (`install`, `entries`, `entradas_plugins`,
`fija_modo_binario`).

Lo que solo corre en este runtime sigue aquí: enganches y anclas por harness
(importan el `harness.py` de cada adapter), el registro del driver de recibos
y la propuesta interactiva del preset del gate.
"""
import argparse
import shlex
import sys
from pathlib import Path

from core import paths as _paths  # rutas del paquete movido
from core import receipt_contract
from core import installation
from core import rust_puente as _puente
from core.layout import ENTRADAS
from core.config import raiz_gestion
import harness as puerto  # CIERRE: única fuente de la ruta de adapters
from core import receipt_contract as contrato


def _llama(subcomando: str, carga: dict) -> dict:
    """Respuesta del binario; el fallo del puente es ValueError, como antes."""
    try:
        return _puente.llamar(subcomando, carga)
    except RuntimeError as exc:
        raise ValueError(str(exc)) from exc


def _dir_adapters(adapters_dir=None) -> Path:
    return Path(adapters_dir) if adapters_dir is not None else Path(puerto._dir_adapters())


def entries(modo="codigo", adapters_dir=None):
    return dict(_llama("dist install", {
        "op": "dist.entries", "modo": modo,
        "adapters_dir": str(_dir_adapters(adapters_dir)),
        "adapters_base": str(_dir_adapters()),
        "modulos": list(ENTRADAS)})["entries"])


def entradas_plugins() -> dict:
    """Solo las entradas de OpenCode: el loader JS y los dos plugins."""
    return {relative: content for relative, content in entries().items()
            if not relative.startswith("scripts/")}


def comando_ancla() -> str:
    """El comando canónico que imprime el ancla; install no sabe qué imprime.

    RUST-ANCLA: el binario `<skill>/bin/relay ancla`, no `python3 …
    relay.py ancla`. Los hooks ya instalados se actualizan con el siguiente
    `relay install`/`skill_al_dia` (conectar_anclas).
    """
    return shlex.join([str(_paths.skill_dir() / "bin" / "relay"), "ancla"])


# F4 (GATE-PRESETS): presets del contrato del gate. `vitest` pertenece a GATE-TS
# (enmienda 19:4x): se referencia, nunca se reescribe desde aquí.
RAIZ_PLANTILLAS = _paths.ruta("templates/gate")


def instalar_enganches(project, adapters_dir=None) -> list:
    """Pide a cada adapter registrado que instale sus propios enganches (P8)."""
    import harness as puerto
    base = str(_dir_adapters(adapters_dir))
    fallidos = []
    for nombre in puerto.registrados(base):
        try:
            instancia = puerto.cargar(base, nombre).crear(str(project))
            primitiva = getattr(instancia, "instalar_guard", None)
            if primitiva:
                primitiva(str(project))
        except puerto.NoSoportado:
            pass
        except Exception:
            fallidos.append(nombre)
    return fallidos


def conectar_anclas(project, comando=None, adapters_dir=None) -> list:
    """Llama a conectar_ancla por cada harness registrado; devuelve los False.

    Los nombres salen del puerto (`harness.registrados`), nunca de un literal
    aquí. Un fallo no ensucia `install()`: el reporte va aparte y la instalación
    de entradas sigue siendo verificable con `check=True`.
    """
    try:
        import harness as puerto
        base = str(_dir_adapters(adapters_dir))
        comando = comando or comando_ancla()
        return [nombre for nombre in puerto.registrados(base)
                if not puerto.conectar_ancla(str(project), comando, nombre, base)]
    except Exception:
        return []


def _claves_gate(project):
    """¿Hay claves del contrato ya declaradas? Config rota cuenta como 'sí'."""
    try:
        datos = contrato.leer(str(project))
    except ValueError:
        return True
    return any(c in datos for c in contrato.CLAVES) or contrato.TABLA_RENUNCIA in datos


def _escribir_preset(project, texto):
    destino = Path(project) / contrato.RUTA_CONFIG
    destino.parent.mkdir(parents=True, exist_ok=True)
    previo = destino.read_text(encoding="utf-8") if destino.exists() else ""
    if previo and not previo.endswith("\n"):
        previo += "\n"
    destino.write_text(previo + texto.rstrip("\n") + "\n", encoding="utf-8")


def proponer_gate(project, confirmar=None):
    """Imprime el preset y pregunta; escribe SOLO con confirmación explícita.

    Devuelve True si escribió. Al final imprime la matriz de
    `python3 scripts/dw/contrato.py <proyecto>` (mismo main, sin subproceso).
    """
    respuesta = _llama("dist install", {"op": "dist.preset",
                                        "project": str(project),
                                        "plantillas": str(RAIZ_PLANTILLAS)})
    ecosistema = respuesta["ecosistema"] or "sin ecosistema"
    texto = respuesta["texto"]
    if _claves_gate(project):
        print("gate ya declarado: no se toca la configuración")
        return False
    print(f"Preset del gate ({ecosistema}):")
    print(texto)
    if confirmar is None:
        try:
            confirmar = input("¿Escribir este preset en .agent-relay/proyecto.toml? [s/N] ")
        except EOFError:
            confirmar = ""
    escribio = str(confirmar).strip().lower() in installation._VALORES_BOOLEANOS
    if escribio:
        _escribir_preset(project, texto)
    try:
        contrato.main([str(project)])
    except ValueError as exc:
        print(f"[aviso] matriz no disponible: {exc}")
    return escribio


def install(project, check=False, replace=False, modo=None, proponer=False, adapters_dir=None):
    auto = installation.modo_auto_hospedado(project)
    modo = modo if modo is not None else installation.modo(project)
    pyz = None
    if modo == "binario":
        from core.config import ruta_binario
        pyz = ruta_binario(str(project))
    respuesta = _llama("dist install", {"op": "dist.install",
                                       "project": str(Path(project).resolve()),
                                       "gestion": raiz_gestion(str(project)),
                                       "adapters_dir": str(_dir_adapters(adapters_dir)),
                                       "adapters_base": str(_dir_adapters()),
                                       "modo": modo, "check": check,
                                       "replace": replace, "auto": auto,
                                       "pyz": pyz or "",
                                       "modulos": list(ENTRADAS)})
    errors = list(respuesta["errores"])
    if not check:
        fallidos = conectar_anclas(project, adapters_dir=adapters_dir)
        if fallidos:
            print("ancla no conectada en: " + ", ".join(fallidos), file=sys.stderr)
        if instalar_enganches(project, adapters_dir):
            print("enganche no instalado en algún adapter", file=sys.stderr)
        receipt_contract.asegurar_driver_registros(str(project))
    if proponer and not check:
        proponer_gate(project)
    return errors


def fija_modo_binario(project) -> None:
    """Declara `relay = "binario"` en el local.toml del proyecto (DIST-MODO)."""
    _llama("dist install", {"op": "dist.fija_modo",
                            "project": str(Path(project).resolve())})


# El de arriba se inscribe: las capas 2 y 3 llaman a las primitivas de capa 0,
# nunca a este módulo. Registro al cargar, antes de cualquier `prepare`.
installation.registrar_operaciones(install, entries, entradas_plugins)


# El instalador es la puerta de arranque: no puede exigir registro para
# instalarse (igual que `relay init`). `--check` solo lee.
SIN_REGISTRO = True


def main(argv=None) -> int:
    """ESTRUCTURA-ENTRADA-UNICA: `relay install` es la única entrada.

    El parser sigue siendo el de siempre: `relay install --help` imprime la
    misma ayuda y devuelve el mismo código que el antiguo `install.py --help`.
    """
    ap = argparse.ArgumentParser(
        prog="relay install",
        description="Instala entradas mínimas; nunca copia la implementación. --check detecta réplicas.")
    ap.add_argument("project", type=Path)
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--replace", action="store_true", help="reemplaza implementaciones antiguas ya revisadas")
    ap.add_argument("--no-gate", action="store_true", help="no propone el preset del gate del ecosistema")
    args = ap.parse_args(argv)
    errors = install(args.project.resolve(), args.check, args.replace,
                     proponer=not args.check and not args.no_gate)
    if errors:
        ap.exit(1, "Entradas ausentes o replicadas: " + ", ".join(errors) + "\n")
    print("OK: entradas canónicas" + (" verificadas" if args.check else " instaladas"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
