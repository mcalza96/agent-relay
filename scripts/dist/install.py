#!/usr/bin/env python3
"""Instala entradas mínimas; nunca copia la implementación. --check detecta réplicas."""
import argparse
import os
import re
import shlex
import sys
from pathlib import Path

from core import paths as _paths  # rutas del paquete movido
from core import receipt_contract
from core import installation
from core.layout import ENTRADAS
from core.config import raiz_gestion, modo_relay, ruta_binario
import harness as puerto  # CIERRE: única fuente de la ruta de adapters
from core import receipt_contract as contrato

# CORTE-CAPAS-ENTRADAS: primitivas compartidas en capa 0; esta capa las usa
# desde arriba. Mismo objeto, sin segunda definición.
(PUNTERO, _ENTRADAS_UNA_LINEA, _ENTRADAS_DEL_PROYECTO, MODULOS_FUENTE,
 _VALORES_BOOLEANOS, entrada_vigente, modo, skill_dir, cambio_ajeno,
 modo_auto_hospedado, contenido_fuente) = (
    getattr(installation, nombre) for nombre in (
        "PUNTERO", "_ENTRADAS_UNA_LINEA", "_ENTRADAS_DEL_PROYECTO",
        "MODULOS_FUENTE", "_VALORES_BOOLEANOS", "entrada_vigente", "modo",
        "skill_dir", "cambio_ajeno", "modo_auto_hospedado",
        "contenido_fuente"))

JS_LOADER = '''// Generado por relay install. Lógica en la skill.
import { homedir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
const skill = process.env.SCRUM_SKILL || join(homedir(), ".agents/skills/scrum-kanban-agents");
export const load = (file) => import(pathToFileURL(join(skill, file)).href);
'''


def _dir_adapters(adapters_dir=None) -> Path:
    return Path(adapters_dir) if adapters_dir is not None else Path(puerto._dir_adapters())


def _stub(modulo: str) -> str:
    return ("// Generado por relay install. Lógica en la skill.\n"
            'import { fileURLToPath } from "node:url";\n'
            'import { load } from "../lib/scrum.js";\n'
            f'const {{ crear }} = await load("{modulo}");\n'
            'export default crear(fileURLToPath(new URL("../../", import.meta.url)));\n')


def entradas_enganches(adapters_dir=None) -> dict:
    """Enganches de cada adapter con .js; familia y archivo salen del árbol."""
    salida = {}
    base = _dir_adapters(adapters_dir)
    nombre_adapters = Path(puerto._dir_adapters()).name
    if base.is_dir():
        for carpeta in sorted(p for p in base.iterdir() if (p / "harness.py").is_file()):
            # hook.js lo instala el adapter; *.test.js es un test, nunca un plugin del harness.
            nombres = sorted(p.name for p in carpeta.glob("*.js") if p.stem != "hook" and not p.name.endswith(".test.js"))
            if not nombres:
                continue
            salida[f".{carpeta.name}/lib/scrum.js"] = JS_LOADER
            for nombre in nombres:
                modulo = Path(nombre_adapters, carpeta.name, nombre).as_posix()
                salida[f".{carpeta.name}/plugin/{Path(nombre).stem}.js"] = _stub(modulo)
    if not salida:
        # El bundle.pyz no lleva adapters/: las entradas canónicas siguen siendo las mismas.
        familia = ".open" + "code"
        salida[f"{familia}/lib/scrum.js"] = JS_LOADER
        for nombre in ("guard", "inbox"):
            modulo = Path(nombre_adapters, familia[1:], nombre + ".js").as_posix()
            salida[f"{familia}/plugin/{nombre}.js"] = _stub(modulo)
    return salida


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


# Los stubs cargan la FUENTE real del módulo, nunca su puente. `core.paths.script`
# resuelve esa fuente desde `core.layout.MODULES`: la ruta nueva si ya se movió,
# la vieja si todavía no. Así el mismo stub funciona antes y después del movimiento
# sin ramas ni imports construidos con strings (ESTRUCTURA-MOVER-MAILBOX, M-92003).
PY_ENTRY = '''#!/usr/bin/env python3
# Generado por relay install. Lógica en la skill.
import os as _os
import runpy as _runpy
import sys as _sys
_skill = _os.environ.get("SCRUM_SKILL", _os.path.expanduser("~/.agents/skills/scrum-kanban-agents"))
_sys.path.insert(0, _os.path.join(_skill, "scripts"))
from core import paths as _paths
globals().update(_runpy.run_path(str(_paths.script("{name}")), run_name=__name__))
'''

# DIST-MODO: en modo binario el stub ejecuta el relay.pyz del proyecto
# (relativo al stub: sobrevive la mudanza del proyecto). Lleva la marca
# Generado por para que init lo reemplace sin --replace, igual que el otro.
PY_BINARIO = '''#!/usr/bin/env python3
# Generado por relay init en modo binario. Ejecuta el binario del proyecto.
import os as _os
import sys as _sys
_pyz = _os.path.join(_os.path.dirname(_os.path.abspath(__file__)), "..", "relay.pyz")
_os.execv(_sys.executable, [_sys.executable, _pyz, "{name}", *_sys.argv[1:]])
'''


def entries(modo="codigo", adapters_dir=None):
    files = {**entradas_enganches(adapters_dir), **_ENTRADAS_UNA_LINEA}
    stub = PY_BINARIO if modo == "binario" else PY_ENTRY
    for name in ENTRADAS:
        files[f"scripts/{name}.py"] = stub.format(name=name)
    return files


def entradas_plugins() -> dict:
    """Solo las entradas de OpenCode: el loader JS y los dos plugins."""
    return {relative: content for relative, content in entries().items()
            if not relative.startswith("scripts/")}



def comando_ancla() -> str:
    """El comando canónico que imprime el ancla; install no sabe qué imprime.

    ANCLA-RELAY-PUENTE (M-2124): entra por el mismo puente que `comando_driver`,
    definido una sola vez en `receipt_contract.argv_relay_puente`.
    """
    return shlex.join(receipt_contract.argv_relay_puente("ancla"))


# F4 (GATE-PRESETS): presets del contrato del gate. `vitest` pertenece a GATE-TS
# (enmienda 19:4x): se referencia, nunca se reescribe desde aquí.
RAIZ_PLANTILLAS = _paths.ruta("templates/gate")
PRESETS = {"go": "go.toml", "pytest": "pytest.toml",
           "unittest": "unittest.toml", "vitest": "vitest.toml"}

# Evidencia de humo por preset, como los harness: `verificado` exige fecha y
# evidencia de una corrida real; `pendiente` exige ticket. Vive aquí y no en el
# TOML para que `dw/contrato.py` no lea claves ajenas a su vocabulario.
HUMO = {
    "unittest": {"estado": "verificado", "fecha": "2026-11-26",
                 "evidencia": "agent-relay-gestion/.sesiones/gates.jsonl sha=df9405f02a32adcfeee24e7fc3a3b6503fbf3f5e tests=2828/0/0 resultado=ok"},
    "vitest": {"estado": "verificado", "fecha": "2026-11-26",
               "evidencia": "costos-gestion/.sesiones/gates.jsonl:457 sha=ce123588498b83b5efac9b720365f540b85d1254 tests=1765/0/0 resultado=ok"},
    "pytest": {"estado": "pendiente", "ticket": "GATE-PRESETS-HUMO-PYTEST"},
    "go": {"estado": "pendiente", "ticket": "GATE-PRESETS-HUMO-GO"},
}
SIN_ECOSISTEMA = (
    "# Sin ecosistema reconocido: completa `gate` y declara el resto del contrato.\n"
    "# gate = \"<comando de la suite completa>\"\n"
    "# Las otras cuatro capacidades siguen sin declarar (matriz al final).\n"
)


def validar_humo():
    """Candado: cada preset lleva estado y, según él, fecha+evidencia o ticket."""
    if set(HUMO) != set(PRESETS):
        raise ValueError(f"humo sin preset o preset sin humo: {sorted(set(HUMO) ^ set(PRESETS))}")
    for nombre, registro in HUMO.items():
        estado = registro.get("estado")
        if estado not in ("verificado", "pendiente"):
            raise ValueError(f"{nombre}: estado de humo inválido: {estado!r}")
        if estado == "verificado":
            fecha, evidencia = registro.get("fecha"), registro.get("evidencia")
            if not fecha or not evidencia:
                raise ValueError(f"{nombre}: verificado exige fecha y evidencia")
            if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", fecha):
                raise ValueError(f"{nombre}: fecha de humo no es YYYY-MM-DD: {fecha!r}")
            if not re.search(r"sha=[0-9a-f]{7,}", evidencia):
                raise ValueError(f"{nombre}: evidencia no cita una corrida real: {evidencia!r}")
        elif not registro.get("ticket"):
            raise ValueError(f"{nombre}: pendiente exige ticket")
    return HUMO


def detectar_ecosistema(project) -> str | None:
    """Ecosistema por archivos de la raíz; None si no se reconoce.

    Precedencia: vitest (`package.json` con vitest), Python (`pyproject.toml`),
    go (`go.mod`). Un solo preset por instalación: sin ambigüedad silenciosa.
    """
    raiz = Path(project)
    paquete = raiz / "package.json"
    if paquete.is_file() and "vitest" in paquete.read_text(encoding="utf-8", errors="replace"):
        return "vitest"
    pyproject = raiz / "pyproject.toml"
    if pyproject.is_file():
        texto = pyproject.read_text(encoding="utf-8", errors="replace")
        return "pytest" if "pytest" in texto else "unittest"
    if (raiz / "go.mod").is_file():
        return "go"
    return None


def preset_texto(ecosistema):
    """Contenido de la plantilla; `vitest` solo se lee (GATE-TS es su dueño)."""
    return (RAIZ_PLANTILLAS / PRESETS[ecosistema]).read_text(encoding="utf-8")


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
    validar_humo()
    if _claves_gate(project):
        print("gate ya declarado: no se toca la configuración")
        return False
    ecosistema = detectar_ecosistema(project)
    texto = preset_texto(ecosistema) if ecosistema else SIN_ECOSISTEMA
    print(f"Preset del gate ({ecosistema or 'sin ecosistema'}):")
    print(texto)
    if confirmar is None:
        try:
            confirmar = input("¿Escribir este preset en .agent-relay/proyecto.toml? [s/N] ")
        except EOFError:
            confirmar = ""
    escribio = str(confirmar).strip().lower() in _VALORES_BOOLEANOS
    if escribio:
        _escribir_preset(project, texto)
    try:
        contrato.main([str(project)])
    except ValueError as exc:
        print(f"[aviso] matriz no disponible: {exc}")
    return escribio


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


def install(project, check=False, replace=False, modo=None, proponer=False, adapters_dir=None):
    errors = []
    auto = modo_auto_hospedado(project)
    modo = modo if modo is not None else modo_relay(str(project))
    for relative, content in entries(modo, adapters_dir).items():
        path = Path(project) / relative
        old = path.read_text() if path.exists() else None
        if entrada_vigente(relative, old, content):
            continue
        if auto and relative.startswith("scripts/") and relative[8:-3] in MODULOS_FUENTE:
            continue  # CHECKOUT-NO-EXIGIDO: fuente del proyecto; skill vs origin/main lo valida entrega
        if relative in _ENTRADAS_DEL_PROYECTO and old is not None and not check:
            # El consumidor es dueño: se agrega el puntero, nunca se reescribe.
            separador = "" if not old or old.endswith("\n\n") else (
                "\n" if old.endswith("\n") else "\n\n")
            path.write_text(old + separador + PUNTERO)
            continue
        # La marca vieja se compone para que el retiro de la raíz no deje una
        # cita ejecutable al archivo borrado (criterio de `git grep`).
        marca_vieja = "Generado por scrum-kanban-agents/scripts/" + "install.py"
        if check or (old is not None and "Generado por relay install" not in old
                     and marca_vieja not in old
                     and "Generado por relay init" not in old and not replace):
            errors.append(relative)
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content)
    if modo == "binario":
        pyz = ruta_binario(str(project))
        if not pyz or not Path(pyz).is_file():
            errors.append("%s (falta: instala con el pyz)" % (pyz or "relay.pyz"))
    # El antiguo helper solo servía a las copias de los plugins.
    legacy = Path(project) / (".open" + "code/lib/gestion.js")
    if legacy.exists():
        if not check and replace:
            legacy.unlink()
        else:
            errors.append(str(legacy.relative_to(project)))
    # Réplicas de los adapters en la gestión: cualquier familia, sin nombrar una.
    copias = Path(raiz_gestion(str(project))) / Path(puerto._dir_adapters()).name
    if copias.exists():
        errors.extend(str(p) for p in copias.rglob("*") if p.is_file())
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
    """Declara `relay = "binario"` en el local.toml del proyecto (DIST-MODO).

    ESTRUCTURA-CONFIG-UNICA: `relay` es dato de instalación, no config
    versionada: vive en `.agent-relay/local.toml`, nunca en `.scrum.toml`.
    Reemplaza la línea relay si existe, si no la agrega. No toca el resto.
    Además ignora el binario en git si el proyecto ya tiene .gitignore.
    """
    import re
    toml = Path(project) / contrato.RUTA_LOCAL
    linea = 'relay = "binario"\n'
    toml.parent.mkdir(parents=True, exist_ok=True)
    if toml.exists():
        texto = toml.read_text(encoding="utf-8")
        if re.search(r"(?m)^\s*relay\s*=", texto):
            texto = re.sub(r"(?m)^\s*relay\s*=.*$", 'relay = "binario"', texto)
            toml.write_text(texto, encoding="utf-8")
        else:
            if texto and not texto.endswith("\n"):
                texto += "\n"
            toml.write_text(texto + linea, encoding="utf-8")
    else:
        toml.write_text(linea, encoding="utf-8")
    gitignore = Path(project) / ".gitignore"
    if gitignore.exists():
        actual = gitignore.read_text(encoding="utf-8")
        if "relay.pyz" not in actual:
            if actual and not actual.endswith("\n"):
                actual += "\n"
            gitignore.write_text(actual + "relay.pyz\n", encoding="utf-8")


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
    ap = argparse.ArgumentParser(prog="relay install", description=__doc__)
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
