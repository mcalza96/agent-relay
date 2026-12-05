"""Gate de verificación (candado, rojo-sin-fix, selección incremental).

Puente (RUST-41): la misma API pública; las decisiones puras viven en
`relay gate --payload-json` (`veredicto.*`, `junit.unir`, `correr.ejecutar`,
`repite.revisar`). La orquestación (fases, temporales, libro, caché) sigue aquí.
"""
from __future__ import annotations

from core import main as refmain, paths as _paths
from pathlib import Path
from datetime import datetime
import contextlib
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from worktree.state import _ancestor, _commit, _estado, git
from worktree.origin import _registrar_gate  # re-export: los módulos de cierre y registro lo importan de aquí
from gate.red import (_correr_rojo_sin_fix, _cruza_completa_pre_fix, _m_p_compartidos,  # re-export: los tests usan dw_gate.*
                   _responde_cache_rojo, _soltar_candado_rojo, _tomar_candado_rojo,
                   _cachear_rojo, _ruta_cache_rojo)
from core.phases import correr_fases  # PERF-29 M-634: antes en el módulo de cierre
from core import receipt_contract as _contrato  # GATE-NUCLEO: nombres del ecosistema


ENTORNO_SUITE = ("PATH", "HOME", "LANG", "LC_ALL", "LC_CTYPE")
# Only stable execution context crosses into the suite.
# Management, harness and test controls stay outside this allowlist.
# The incremental selector injects its import path as an explicit argument.
# The gate-cola mark (SUITE-UNA-VEZ) is an explicit runtime value too.
# Keep the allowlist closed when adding test-specific controls.
# TMPDIR/TMP/TEMP are not inherited: `_correr_en_temporal` sets them to a
# per-run temp, so no runner can see config planted in the machine's temp.


# DREAM-UMBRALES §0 (dueño, M-189): el gate deja una fila por corrida en
# `<gestion>/.sesiones/gates.jsonl` (NUNCA en metricas.jsonl: dream la lee por
# posición y cada fila es una sesión; mezclar tipos rompe `_agregar` y el cursor).
GATES = "gates.jsonl"

MAIN = refmain.REF  # destino de una entrega sin línea (GATE-ENTREGA-EN-LINEA)

# SUITE-AL-MERGEAR: etapa que corre la suite completa; `gate_entrega` se usa en
# el resto. El valor vive aquí para no declarar una etapa nueva en el núcleo.
_ETAPA_MERGEAR = "mergear"


def _llamar(carga: dict, timeout: float = 60) -> dict:
    from core import rust_puente
    return rust_puente.llamar("gate", carga, timeout=timeout)


def verde(fila: dict) -> bool:
    """Único predicado de verde: sin resultados declarados, el conteo del JUnit manda."""
    return bool(_llamar({"op": "veredicto.verde", "resultado": fila.get("resultado"),
                         "sha": fila.get("sha"), "sin": fila.get("sin") or [],
                         "modo": fila.get("modo", "completa"),
                         "tiene_tests": "tests" in fila,
                         "tests_nulo": fila.get("tests") is None,
                         "cruza": _cruza_completa_pre_fix(fila)})["verde"])


def _perfil_de_salida(salida: str) -> dict | None:
    """Único lector del perfil que el runner paralelo pliega en su línea [paralelo].

    El tiempo por worker vive solo en `worker-N.log` y el por módulo en el
    JUnit; con esto ambos viajan en la fila de `gates.jsonl`, al lado de
    `fases` (que mide por comando de fase). `python_parallel.correr()` lo
    agrega a `[paralelo] junit unido:` para no abrir un bloque nuevo en stdout
    (GATE-LOG-CON-TRAZA). Sin Processes: solo parsea texto.
    """
    marca = " perfil="
    for linea in (salida or "").splitlines():
        if not linea.startswith("[paralelo] junit unido:") or marca not in linea:
            continue
        try:
            dato = json.loads(linea.rsplit(marca, 1)[1])
        except (ValueError, TypeError):
            continue
        if (isinstance(dato, dict) and isinstance(dato.get("workers"), dict)
                and isinstance(dato.get("modulos"), dict)):
            return dato
    return None


def _registrar_perfil(fila: dict, salida: str) -> None:
    """Agrega el perfil a la fila del gate si la corrida lo emitió."""
    perfil = _perfil_de_salida(salida)
    if perfil:
        fila["workers"] = perfil["workers"]
        fila["modulos"] = perfil["modulos"]


def _declara_resultados(project: str) -> bool:
    """¿El proyecto declara `junit`? Lo dice el contrato, no un parser propio."""
    from core import receipt_contract as contrato
    return contrato.matriz(project)["resultados"]["estado"] == "declarada"


SIN_JUNIT = ('gate sin junit: declara junit = "reports/junit.xml" en .agent-relay/proyecto.toml '
             'y emite un JUnit con la suite; sin resultados el gate no da veredicto')


def _exigir_junit(project: str) -> None:
    """JUNIT-OBLIGATORIO, alcance 1: sin `junit` el gate es error, no veredicto.

    Un solo punto para la completa y la incremental: ni verde, ni rojo con
    conteo inventado, ni excepción por test en el núcleo.
    """
    if not _declara_resultados(project):
        raise ValueError(SIN_JUNIT)


def _leer_junits(temporal: str, relativos: list, project: str) -> tuple:
    """Une los JUnit de `junit=[...]`; el lector vive en `gate.boundary` (RUST-41)."""
    import gate.boundary as frontera
    return frontera._leer_junits(temporal, relativos, project)


def _junits(project: str) -> list:
    """JUnits declarados (`junit = "..."` o `junit = [...]`), normalizados a lista.

    RUST-02: cada fase del gate escribe su propio JUnit (Python
    `reports/junit.xml`, Rust `reports/junit-rust.xml`) y el veredicto une
    los conteos. Con una sola cadena se usa `contrato.junit` (misma
    validación y mismo punto de parche que antes); con una lista cada
    elemento se valida igual: relativo dentro del árbol, sin `..` ni
    absoluto. Un valor inválido es error de configuración y el gate queda rojo.
    """
    from core import receipt_contract as contrato
    valor = contrato.leer(project).get("junit")
    if not isinstance(valor, (list, tuple)):
        unico = contrato.junit(project)
        return [unico] if unico else []
    for visto in valor:
        if (not isinstance(visto, str) or not visto or os.path.isabs(visto)
                or ".." in visto.split("/")):
            raise ValueError(f"junit debe ser relativo dentro del árbol del gate: {visto!r}")
    return list(valor)


def _filas_gate(project: str) -> list:
    """Filas del proyecto en gates.jsonl; único lector (solo lectura).

    Memo por ruta con (inodo, tamaño, mtime): sin cambios no abre; con append
    lee solo lo agregado; si se reemplaza o recorta, relee desde cero. Devuelve
    copias: un llamador que modifica una fila no ensucia el memo.
    """
    import copy
    import core.config as gestion
    import core.records as registros
    nombre = os.path.basename(os.path.abspath(project))
    raiz = gestion.raiz_gestion(project)
    ruta = os.path.join(raiz, ".sesiones", GATES)
    try:
        return [dict(copy.deepcopy(f), gestion=raiz) for f in registros.memoria(raiz, "gates").filas_jsonl()
                if f.get("proyecto") == nombre]
    except (OSError, ValueError):
        return []


def filas_gate(project: str) -> list:
    """Superficie pública de `_filas_gate` para lectores de otras capas."""
    return _filas_gate(project)


def _guardar_log(project: str, fila: dict, salida: str) -> None:
    """Cada corrida deja su salida en gate-logs/<sha12>-<inicio>.log; la fila la cita solo en rojo/tope.

    GATE-JUNIT-PERSISTE: en rojo/tope con fallos conocidos deja además
    `<mismo-nombre>.fallos.txt` (un nombre por línea, formato de
    `fallos-conocidos.txt`) tomado de la fila ya parseada (`_fallos`),
    sin re-parsear el XML; la fila roja lo cita en `fallos_txt` además del log.
    En verde (y demás no-rojos) no se deja rastro: se retira el resto del mismo
    nombre si lo hubiera y la fila no cita nada.
    """
    import core.config as gestion
    try:
        sha = (fila.get("sha_dev") or fila.get("sha") or "sin-sha")[:12]  # entrega: sha del dev, no el de la fusión
        base = os.path.join(gestion.raiz_gestion(project), ".sesiones", "gate-logs")
        os.makedirs(base, exist_ok=True)
        tallo = f"{sha}-{datetime.fromisoformat(fila['inicio']):%Y%m%d%H%M%S}"
        ruta = os.path.join(base, tallo + ".log")
        if salida:
            with open(ruta, "w", encoding="utf-8") as f:
                f.write(salida)
        if fila.get("resultado") not in ("rojo", "tope"):
            fila.pop("fallos_txt", None)
            resto = os.path.join(base, tallo + ".fallos.txt")
            if os.path.isfile(resto):
                os.remove(resto)
            return  # el log queda; la fila verde no lo cita
        if salida:
            fila["log"] = ruta
        fallos = fila.get("fallos")
        if isinstance(fallos, list) and fallos:
            ruta_fallos = os.path.join(base, tallo + ".fallos.txt")
            with open(ruta_fallos, "w", encoding="utf-8") as f:
                f.write("\n".join(str(n) for n in fallos) + "\n")
            fila["fallos_txt"] = ruta_fallos
    except Exception as exc:
        print(f"aviso: no se pudo guardar el log del gate: {exc}", file=sys.stderr)
        return


class GateRojo(ValueError):
    """Rojo del gate con la lista completa de fallos (el mensaje cita solo tres)."""

    def __init__(self, detalle: str, fallos: list | None = None):
        super().__init__(detalle)
        self.fallos = list(fallos or [])


def _detalle_rechazo(codigo: int, fallos: list | None, incremental: bool, salida: str = "") -> str:
    return str(_llamar({"op": "veredicto.detalle", "codigo": codigo, "salida": salida[-4000:],
                        "fallos": list(fallos or []),
                        "incremental": incremental})["detalle"])


def tests_del_detalle(detalle: str | None) -> list[str]:
    """Los tests que nombra el aviso de rojo, como máximo tres (costo acotado).

    El JUnit da `modulo.Clase > test` y el cargador quiere puntos: se normaliza
    aquí, en el único lector del aviso, para que el runner reciba selectores.
    """
    lista = str(detalle or "").partition("tests fallidos:")[2]
    return [n.strip().replace(" > ", ".") for n in lista.split(",")
            if n.strip()][:3]


def selectores(project: str, tests: list[str]) -> list[str]:
    """Nombres del JUnit → rutas de archivo de test que la plantilla `rojo` puede correr.

    Pública: `dw.gate` la expone por el alias y los tests la llaman por este
    mismo nombre, sin acceder a un privado del módulo.

    El JUnit nombra los tests relativos a la raíz de `tests_glob`
    (`integration.gate.test_x.Clase > test_y`). El cargador de la plantilla
    (el adapter declarado en el contrato) solo importa rutas de archivo: un
    nombre punteado aunque lleve el prefijo del glob
    (`scripts.tests.integration...`) acaba en un test de importación fallida,
    no en el fallo del test, y la atribución sale `no-concluyente` con código 1
    (G-2446).
    La ruta sale del glob declarado y del módulo del nombre, sin literal de
    lenguaje ni importedores nuevos; la extensión se toma de este archivo.
    """
    raiz = _contrato.tests_glob(project).split(",")[0].strip()
    dirdesc = Path(raiz).parent.as_posix()
    extension = Path(__file__).suffix
    selectores = []
    for test in tests:
        partes = str(test).strip().split(".")
        # La clase es el primer componente con mayúscula: lo anterior es el módulo.
        fin = next((i for i, p in enumerate(partes) if p[:1].isupper()), len(partes))
        modulo = "/".join(partes[:fin])
        selectores.append(f"{dirdesc}/{modulo}{extension}" if modulo else str(test).strip())
    return selectores


def _nombre(test) -> str:
    """`modulo.Clase > test` (JUnit) y `modulo.Clase.test` (selector) son el mismo test."""
    return str(test).strip().replace(" > ", ".")


def _clave(test) -> str:
    """Identidad del test para comparar corridas: `modulo.Clase.test`, sin paquete ni subtest.

    El runner acotado reporta el módulo sin su paquete (`test_x.Clase.t` por
    `integration.cli.test_x.Clase.t`) y el subtest con parámetros
    (`t (comando='x')`): las dos formas nombran el mismo test.
    """
    nombre = re.sub(r"\s*\(.*\)\s*$", "", _nombre(test))
    return ".".join(nombre.split(".")[-3:])


def fallan_en_base(project: str, base: str, tests: list) -> set | None:
    """Rojos que también fallan sobre `base`: la fila completa del árbol (cargo y Python), si no
    solo `tests` (GATE-BASE-SELECCION: la completa duplicaba el merge) y, sin conclusión, el gate."""
    if not [t for t in tests or [] if str(t).strip()]:
        return None
    try:
        arbol = git(project, "rev-parse", f"{_commit(project, base)}^{{tree}}")
        de_base = lambda: [f for f in _filas_gate(project) if f.get("tree") == arbol  # noqa: E731
                           and f.get("modo") == "completa" and isinstance(f.get("fallos"), list)]
        if not (filas := de_base()) and (rojos := _rojos_en(project, base, list(tests))[0]) is not None:
            return rojos
        if not filas:
            with contextlib.suppress(ValueError):
                gate(project, _commit(project, base), etapa=_ETAPA_MERGEAR, gate_base=base)
            filas = de_base()
        return {_clave(n) for f in filas for n in f["fallos"]} if filas else None
    except Exception:
        return None


def rojos_heredados(project: str, base: str, exc: ValueError) -> list | None:
    """Tests rojos que ya fallan igual en la base, o None si hay un rojo nuevo.

    ENTREGA-ROJO-DE-BASE y MERGE-ROJO-DE-BASE: TODOS los rojos de la corrida
    (`GateRojo.fallos`; sin ella, los que nombra el aviso) se corren juntos
    sobre la base. Solo si cada uno falla también ahí son heredados. Un rojo
    nuevo (verde en base o inexistente ahí), una corrida sin resultados o un
    aviso sin tests da None y el llamador rechaza (fail-closed).
    """
    tests = [_nombre(t) for t in (getattr(exc, "fallos", None) or tests_del_detalle(str(exc)))]
    if not tests or not base:
        return None
    en_base = fallan_en_base(project, base, tests)
    if en_base is None or not {_clave(t) for t in tests} <= {_clave(n) for n in en_base}:
        return None
    return tests


def gate_heredando(correr, project: str, fusion: str, base: str, **kwargs) -> None:
    """MERGE-ROJO-DE-BASE (dueño 2026-12-02): la puerta de `mergear` sobre una F.

    Corre el gate de la F con `correr` (el `gate` del llamador); si sale rojo y cada test rojo falla igual sobre la
    base de esa F (`rojos_heredados`), la F pasa: el merge no rompe main, ya
    venía roto. Un rojo nuevo, no concluyente o el tope siguen rechazando.
    """
    try:
        correr(project, fusion, gate_base=base, **kwargs)
    except TopeExcedido:
        raise
    except ValueError as exc:
        if (heredados := rojos_heredados(project, base, exc)) is None:
            raise
        print(f"aviso: rojo heredado de la base {base[:12]}, la F pasa: {', '.join(heredados)}",
              file=sys.stderr)


def atribuir_rojo(project: str, base: str, tests: list[str]) -> tuple[str, str]:
    """Corre solo `tests` (≤3) sobre `base` en el worktree temporal del gate.

    Devuelve (veredicto, detalle) con veredicto `main-rojo` (fallan en main),
    `pr-rojo` (pasan en main) o `no-concluyente`. Usa la plantilla `rojo`
    declarada con selección explícita: nunca corre la suite. Fail-closed: sin
    comando, sin resultados, error de carga/tope o código raro no concluye.
    """
    seleccion = [str(t).strip() for t in (tests or [])[:3] if str(t).strip()]
    if not seleccion:
        return "no-concluyente", "sin tests en el aviso"
    rojos, motivo = _rojos_en(project, base, seleccion)  # el ERROR del mismo test también es rojo de base
    if rojos is None:
        return "no-concluyente", motivo
    return ("main-rojo", ", ".join(sorted(rojos)[:3])) if rojos else ("pr-rojo", "")


def _rojos_en(project: str, base: str, seleccion: list) -> tuple:
    """(rojos sobre `base` | None si no concluye, motivo): solo `seleccion`, plantilla `rojo`."""
    try:
        plantilla = _contrato.rojo(project)
        if not plantilla or "{tests}" not in plantilla:
            return None, "sin comando rojo declarado"
        comando = plantilla.replace(
            "{tests}", " ".join(shlex.quote(t) for t in selectores(project, seleccion)))
        codigo, _salida, politica = _tres(_correr_en_temporal(
            project, _commit(project, base), comando,
            despues=lambda temporal: _resumen_junit(project, temporal)))
        resumen = politica[0] if politica else None
        if resumen is None or not resumen.get("tests"):
            return None, "la corrida no dejó resultados"
        nombres = {_clave(n) for n in resumen.get("nombres") or []}
        if (resumen.get("errores") and not {_clave(t) for t in seleccion} & nombres) or codigo not in (0, 1):
            return None, f"el runner de atribución falló (código {codigo})"  # ERROR ajeno al test
        if resumen.get("fallidos") or resumen.get("errores"):
            return nombres or {_clave(t) for t in seleccion}, ""
        return (set(), "") if codigo == 0 else (None, f"código {codigo} sin fallos declarados")
    except Exception as exc:
        return None, str(exc).strip().splitlines()[0] or type(exc).__name__


class TopeExcedido(ValueError):
    """El gate no terminó antes del tope: ya está muerto y el gate queda rojo."""


def _tope_gate(project: str) -> int:
    """Tope del gate en segundos: `gate_tope_s` de umbrales (900 por defecto).

    Única lectura: `_verificar_gate` y `_correr_en_temporal` pasan por aquí;
    el parcial del proyecto (`<gestion>/umbrales.json`) lo ajusta."""
    import core.thresholds as umbrales
    return umbrales.leer(project)["gate_tope_s"]


def _correr_con_tope(args: list, cwd: str, env: dict | None, tope: int) -> tuple:
    """Corre `args` con tope en segundos; devuelve (código, salida combinada).

    Pasado el tope el hijo muere y se lanza TopeExcedido con la cola del log,
    para que el gate quede rojo. Misma firma y mismo `env` ya filtrado que
    antes: el `TMPDIR` por corrida sigue viajando en el prefijo del shell que
    arma `_correr_en_temporal`, no en este dict.
    """
    import tempfile as _temporal
    salida = _llamar({"op": "correr.ejecutar", "argv": list(args), "cwd": cwd,
                      "entorno": {}, "permitir": [],
                      "extra": dict(env or {}),
                      "tmpdir": (env or {}).get("TMPDIR") or _temporal.gettempdir(),
                      "tope_s": tope}, timeout=tope + 60)
    if salida.get("expiro"):
        cola = "\n".join((salida.get("salida") or "").splitlines()[-20:])
        raise TopeExcedido(f"gate excedio el tope de {tope} s; probable test colgado"
                           + (f"\n{cola}" if cola else ""))
    codigo = salida.get("codigo")
    # El hijo muerto por señal no deja código (null): nunca es éxito.
    return (codigo if codigo is not None else 1), salida.get("salida") or ""


def _verdes(project: str, tree: str, marcar: bool = False, *, git=None) -> bool:
    """Caché por árbol con el mismo `verde` que la vía sin regate."""
    git = git or globals()["git"]  # el llamador puede pasar su `git` (tests con dobles)
    ruta = Path(git(project, "rev-parse", "--path-format=absolute", "--git-common-dir")) / "scrum-gate-verde"
    en_arbol = ruta.is_file() and tree in ruta.read_text().split()
    if en_arbol:  # la marca vale si el árbol no tiene filas o su último veredicto real es verde
        from worktree import evidence as evidencia
        propias = [f for f in _filas_gate(project) if f.get("tree") == tree]
        en_arbol = not propias or evidencia.verde_vigente(propias, tree) is not None
    if marcar and not en_arbol:
        with ruta.open("a") as f:
            f.write(tree + "\n")
    return en_arbol


def gate(project: str, sha: str, ticket: str | None = None, pr: int | None = None, *,
         etapa: str | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
         motivo: str | None = None, regate: str | None = None, sha_dev: str | None = None) -> str:
    """Veredicto del gate sobre el SHA exacto; verde retorna el SHA, rojo es ValueError.

    `motivo` deja constancia en la fila de por qué se corrió la completa.

    Con `gate = "<comando>"` en .agent-relay/proyecto.toml corre el comando con `sh -c` en un
    worktree temporal limpio de ese SHA (con las dependencias enlazadas) y lo retira
    siempre. Con `gate = [...]` corre una fase por elemento, en orden y con
    corte en el primer rojo (RUST-02: Python, nextest y clippy); cada fase
    escribe su propio JUnit (`junit = [...]`) y el veredicto une los conteos.
    Sin `gate` corre `scripts/verificar-commit.sh <sha>` en el
    checkout principal, igual que hoy.

    GATE-COLA: la concurrencia la pone la cola visible (el worker corre un pedido a la
    vez por defecto); el gate ya no pide cupo. `espera` es lo esperado en la cola.

    DREAM-UMBRALES §0: cada corrida que corre deja 1 fila en `<gestion>/.sesiones/gates.jsonl` (`inicio`, `proyecto`, `ticket`, `pr`,
    `sha` del head gateado, `gate_base` (G: merge-base del main pedido con `sha`,
    MERGE-SIN-REGATE / GATE-BASE-REAL), `tree`, `fallos` (FAIL/ERROR o módulos
    si hay JUnit; [] si verde; None si no se identificaron), `clase` (GATE-COLA: prioridad en la cola),
    `espera_s`, `duracion_s`, `resultado` ok|rojo|tope, `carga_1m` al partir).
    `espera_s` es lo esperado en la cola y `duracion_s` la corrida sola (QTEST-6 paso 7: antes la duración incluía la espera); entero, mínimo 1 para que una corrida real nunca registre 0.
    El registro es best-effort (ver `_registrar_gate`); con caché verde no corre la suite
    y, si recibe `etapa`, deja fila `cache` (cubre a la entrega).
    MERGE-ETAPAS: `etapa` (p. ej. "fusionado") marca la fila del gate que corre
    dentro de mergear, sin cambiar el veredicto.
    Punto 6: las incrementales (`ok-incremental`, etapa "incremental") no marcan
    la caché verde ni sirven de base: solo la completa pasó en este árbol.
    """
    _exigir_junit(project)
    tip = _commit(project, sha)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    # GATE-BASE-REAL: anota el main que el árbol probado contiene, no el tip del momento.
    base = gate_base or (MAIN if etapa == "entrega" else None)
    if base:
        gate_base = git(project, "merge-base", base, tip)
    if regate:
        motivo = f"regate: {regate}"
    fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
            "proyecto": os.path.basename(os.path.abspath(project)),
            "ticket": ticket, "pr": pr, "clase": clase, "sha": tip, "tree": tree,
            **({"etapa": etapa} if etapa else {}),
            **({"gate_base": gate_base} if gate_base else {}),
            **({"motivo": motivo} if motivo else {}),
            **({"regate": regate} if regate else {}),
            **({"sha_dev": sha_dev} if sha_dev else {})}
    from core import receipt_contract as contrato
    if contrato.gate_entrega(project) is None:
        fila["sin"] = ["afectados"]  # enmienda 2 punto 10: sin el contrato corre completa
    if not regate and _verdes(project, tree):
        # Sin etapa no se audita: 0 filas nuevas. Con etapa (entrega sobre un
        # árbol que ya pasó la completa) deja la fila `cache`.
        if etapa is not None:
            fila.update(resultado="cache", fallos=[], espera_s=0, duracion_s=0, salida_por_hilo=True,
                        carga_1m=_carga_1m(), modo="completa", tests=None)
            _registrar_gate(project, fila)
        return tip  # mismo árbol ya verde: no se recompila
    import gate.boundary as frontera  # lector único del JUnit (RUST-41 R6)
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado, fallos, politica, salida, fases = "rojo", None, None, "", {}
    try:
        try:
            codigo, politica, salida = _verificar_gate(project, tip, fases=fases,
                                                       gate_base=gate_base, etapa=etapa)
        except TopeExcedido:
            resultado = "tope"
            raise
        if salida:
            sys.stdout.write(salida)
        resumen, avisos = politica if politica else (None, [])
        tests = frontera.conteo(resumen)
        fila["tests"] = tests
        if resumen is None or resumen["tests"] == 0:
            # Sin resultados no es verde: infraestructura, nunca pase vacuo.
            resultado = "rojo"
            fila["motivo"] = "sin-resultados"
            raise ValueError("gate sin resultados: JUnit declarado ausente, inválido o vacío")
        if codigo or _conteo_con_fallos(tests):
            resultado = "rojo"
            fallos = frontera._fallos(resumen)
            raise GateRojo(_detalle_rechazo(codigo, fallos, incremental=False, salida=salida), fallos)
        resultado = "ok"
        fallos = []
    finally:
        total = time.monotonic() - t0
        fila.update(fallos=fallos, espera_s=round(espera, 2), duracion_s=max(1, round(total)), salida_por_hilo=True,
                    resultado=resultado, carga_1m=carga, modo="completa", **({"fases": fases} if fases else {}))
        if politica is not None:
            resumen, avisos = politica
            if resumen is not None:
                fila["junit"] = resumen
                if resumen.get("nombres"):
                    fila["fallos"] = resumen["nombres"]
                if resumen["flaky"]:
                    fila["flaky"] = resumen["flaky"]
            fila["avisos"] = avisos
        _registrar_perfil(fila, salida)
        _guardar_log(project, fila, salida)
        _registrar_gate(project, fila)
    _verdes(project, tree, marcar=verde(fila))
    return tip


def _env_gate(project: str, tip: str, gate_base: str | None = None) -> dict:
    """GATE_BASE/GATE_HEAD del comando declarado: un solo punto para entrega y regate.

    Salen del árbol y del head, nunca del ambiente: el hijo de un gate
    hereda los GATE_* del padre, y un gate anidado (un test) los tomaría por
    suyos (GATE-BASE-AMBIENTAL). GATE-SELECCION-BASE: la base de selección es
    `merge-base(origin/main, head)`, no la del pedido: integrar main no agranda
    la selección. R2: si el árbol que corre el gate no trae la ref de main, la
    base sale del propio head (el main que integró como segundo padre), antes
    que de la base del pedido: la regla nueva rige también en el temporal.
    """
    for origen in (refmain.REF, f"{tip}^2"):
        try:
            return {"GATE_BASE": git(project, "merge-base", origen, tip),
                    "GATE_HEAD": tip}
        except ValueError:
            continue
    return {**({"GATE_BASE": gate_base} if gate_base else {}),
            "GATE_HEAD": tip}


def _verificar_gate(project: str, tip: str, fases=None, gate_base: str | None = None,
                    etapa: str | None = None):
    """(codigo, politica, salida): corre el gate y devuelve la salida combinada.

    No lanza por rojo (codigo != 0; el llamador decide con `fallos`); el
    TopeExcedido se propaga (el gate queda rojo por tope). Punto 6: la salida
    vuelve para identificar los módulos que fallaron (antes se imprimía y se
    perdía); `gate()` la reemite tal cual por stdout. GATE-SALIDA-POR-HILO: la
    salida se toma del valor devuelto, nunca de un `redirect_stdout` de proceso
    (dos gates en hilos se pisaban el `sys.stdout`).
    """
    import core.config as gestion  # import perezoso: el comando del gate lo lee de gestion
    from core import receipt_contract as contrato
    tope = _tope_gate(project)
    comando = gestion.gate(project)
    extra = {}  # tiempos: `_leer_junit` ya los registra desde el JUnit
    # GATE-FAIL-FAST (enmienda 2): entrega y regate corren `gate_entrega` con
    # GATE_BASE/GATE_HEAD; mergear sigue corriendo la suite completa (SUITE-AL-MERGEAR).
    entrega = contrato.gate_entrega(project) if etapa != _ETAPA_MERGEAR else None
    if entrega:
        comando = entrega
        extra.update(_env_gate(project, tip, gate_base))
    if comando is None:
        verifier = Path(project) / "scripts/verificar-commit.sh"
        if not verifier.is_file():
            raise ValueError('sin gate para el proyecto: declara gate = "<comando>" en .agent-relay/proyecto.toml '
                             "o agrega scripts/verificar-commit.sh")
        codigo, salida = _correr_con_tope(["bash", str(verifier), tip], project, None, tope)
        # El verifier corre en el proyecto (sin temporal): el JUnit declarado
        # se lee de la misma raíz, con el lector único de siempre.
        politica = _politica_tests(project, project)
    else:
        codigo, salida, politica = _tres(_correr_en_temporal(
            project, tip, comando, tope=tope, extra_env=extra,
            despues=lambda temporal: _politica_tests(project, temporal), fases=fases))
    return codigo, politica, salida


def _conteo_con_fallos(conteo: dict | None) -> bool:
    """Único punto del veredicto por conteo, completo e incremental.

    GATE-OK-CON-FALLOS: rojo aunque el comando saliera con 0 si la corrida
    principal trae fallidos o errores. Los `FAILED` de fixtures anidados no
    cuentan (los resuelve el conteo de la principal).
    """
    return bool(_llamar({"op": "veredicto.conteo",
                         "fallidos": (conteo or {}).get("fallidos") or 0,
                         "errores": (conteo or {}).get("errores") or 0})["con_fallos"])


# GATE-FAIL-FAST (enmienda 2): la selección vive en el adapter del contrato,
# no aquí. Se re-exporta para los llamadores del núcleo; el núcleo ya no trae
# `ast` ni el descubrimiento, y el módulo baja neto (~130 líneas menos).
import importlib.util as _ilu
import harness as puerto  # CIERRE: única fuente de la ruta de adapters
_ADAPTER = Path(puerto._dir_adapters(), "gate", _contrato.ADAPTER)
_seleccion = None
if _ADAPTER.is_file():  # DIST-BIN: el relay.pyz no trae adapters/ al lado de scripts/
    _esp = _ilu.spec_from_file_location("gate_adapter", _ADAPTER)
    _seleccion = _ilu.module_from_spec(_esp)
    _esp.loader.exec_module(_seleccion)


def _adapter_chokepoint():
    """El adapter consulta el mismo `git` y la misma config que el núcleo.

    Punto único: los tests doblan `dw_gate.git` / `dw.contrato`, no el módulo
    del adapter. Así la mudanza no cambia quién puede interceptar una consulta.
    """
    if _seleccion is None:
        return
    _seleccion._git = git
    from core import receipt_contract as contrato
    _seleccion._compartidos = contrato.compartidos


def _forma_descubrimiento(comando):
    return _seleccion._forma_descubrimiento(comando) if _seleccion else None


def _comando_incremental(comando, modulos):
    return _seleccion._comando_incremental(comando, modulos) if _seleccion else None


def _stems_globales(project, revs, solo_tests_bajo=None):
    _adapter_chokepoint()
    return _seleccion._stems_globales(project, revs, solo_tests_bajo) if _seleccion else set()


def _modulos_afectados(project, base, head, dirdesc):
    """Selección del adapter: nunca escala (SUITE-AL-MERGEAR corre la completa)."""
    _adapter_chokepoint()
    if not _seleccion:
        return (None, "sin adapter")
    return _seleccion._modulos_afectados(project, base, head, dirdesc)


def _seleccion_gate(project: str, base: str | None, head: str, pr: int | None = None) -> tuple:
    """("incremental", desde, modulos) o ("sin-seleccion", motivo), contra el destino.

    Solo para el camino histórico sin `gate_entrega` (deuda, ver reporte); nunca escala.
    """
    import core.config as gestion
    forma = _forma_descubrimiento(gestion.gate(project))
    if forma is None:
        return ("sin-seleccion", "el gate no es reescribible")
    try:
        head = _commit(project, head)
        desde = git(project, "merge-base", base or MAIN, head)
    except ValueError:
        return ("sin-seleccion", "sin merge-base con el destino en local")
    modulos, motivo = _modulos_afectados(project, desde, head, forma[2])
    if not modulos:
        return ("sin-seleccion", motivo or "sin módulos afectados identificables")
    return ("incremental", desde, modulos)


def _gate_incremental(project: str, tip: str, modulos: list, base: str, ticket: str | None = None,
                       pr: int | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
                       sha_dev: str | None = None, comando: str | list | None = None) -> str:
    """Corre `comando` (el declarado o el reescrito) en el camino único.

    Fila `entrega` con el comando declarado, `incremental` en el camino viejo.
    No marca el verde del árbol: se reserva a la suite completa (ver `gate()`).
    """
    import core.config as gestion
    _exigir_junit(project)
    tip = _commit(project, tip)
    tree = git(project, "rev-parse", f"{tip}^{{tree}}")
    if _verdes(project, tree):
        return tip  # mismo árbol ya verde: no se re-corre
    declarado = comando is not None
    extra = _env_gate(project, tip, gate_base) if declarado else {}
    if declarado:
        print(f"[gate-entrega] comando declarado: {comando}")
    else:
        # Camino histórico sin `gate_entrega`: solo para proyectos sin migrar (deuda, ver reporte).
        reescrito = _comando_incremental(gestion.gate(project), modulos)
        if reescrito is None:
            print("[gate-incremental] gate no reescribible al correr: sin selección, la completa corre al mergear")
            return tip
        argv, dirdesc = reescrito
        comando = shlex.join(argv)
        anterior = os.environ.get(_contrato.CLAVE_RUTA)
        extra[_contrato.CLAVE_RUTA] = dirdesc + (os.pathsep + anterior if anterior else "")
        print(f"[gate-incremental] base {base[:12]}: {' '.join(modulos)}")
    inicio = datetime.now().astimezone().isoformat(timespec="seconds")
    try:
        carga = round(os.getloadavg()[0], 2)
    except OSError:
        carga = None
    t0 = time.monotonic()
    resultado, fallos, salida, politica = "rojo", None, "", None
    fila = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "clase": clase,
        "sha": tip, "tree": tree,
        "etapa": "entrega" if declarado else "incremental",
        "base": base, "modulos": modulos,
        "comando": comando, "gate_base": gate_base,
        **({"sha_dev": sha_dev} if sha_dev else {}),
        "espera_s": round(espera, 2),
        "duracion_s": 0, "salida_por_hilo": True,
        "resultado": resultado, "fallos": fallos, "carga_1m": carga,
        "modo": "incremental"}
    import gate.boundary as frontera  # lector único del JUnit (RUST-41 R6)
    relativos = _junits(project)
    try:
        codigo, salida, politica = _tres(_correr_en_temporal(
            project, tip, comando, extra_env=extra,
            despues=(lambda temporal: _leer_junits(temporal, relativos, project)) if relativos else None))
        if salida:
            sys.stdout.write(salida)
        resumen, avisos = politica if politica else (None, [])
        tests = frontera.conteo(resumen)
        fila["tests"] = tests
        if resumen is None or resumen["tests"] == 0:
            resultado = "rojo"
            fila["motivo"] = "sin-resultados"
            raise ValueError("gate incremental sin resultados: JUnit declarado ausente, inválido o vacío")
        if _conteo_con_fallos(tests) or codigo:
            resultado = "rojo"
            fallos = frontera._fallos(resumen)
            raise GateRojo(_detalle_rechazo(codigo, fallos, incremental=True, salida=salida), fallos)
        resultado = "ok-incremental"
        fallos = []
    except TopeExcedido:
        resultado = "tope"
        raise
    finally:
        total = time.monotonic() - t0
        fila.update(duracion_s=max(1, round(total)), resultado=resultado, fallos=fallos)
        if politica is not None:
            resumen, avisos = politica
            if resumen is not None:
                fila["junit"] = resumen
                if resumen.get("nombres"):
                    fila["fallos"] = resumen["nombres"]
            fila["avisos"] = avisos
        _registrar_perfil(fila, salida)
        _guardar_log(project, fila, salida)
        _registrar_gate(project, fila)
    # Sin marcar el verde: esa caché se reserva a la suite completa (ver `gate()`).
    return tip


def _gate_entrega(project: str, head: str, base: str | None, ticket: str | None = None,
                  pr: int | None = None, gate_base: str | None = None, clase: str = "mejora", espera: float = 0.0,
                  sha_dev: str | None = None) -> str:
    """Corre el `gate_entrega` declarado sin saber de módulos: Python, jest, da lo mismo.

    Sin comando, guard histórico para proyectos sin migrar (deuda en el reporte).
    """
    from core import receipt_contract as contrato
    comando = contrato.gate_entrega(project)
    comun = dict(ticket=ticket, pr=pr, gate_base=gate_base, clase=clase,
                 espera=espera, sha_dev=sha_dev)
    if comando is not None:
        return _gate_incremental(project, head, [], base, comando=comando, **comun)
    seleccion = _seleccion_gate(project, base, head, pr)
    if seleccion[0] != "incremental":
        print(f"[gate-seleccion] sin selección ({seleccion[1]}): la completa corre al mergear")
        _registrar_gate(project, {
            "inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
            "proyecto": os.path.basename(os.path.abspath(project)),
            "ticket": ticket, "pr": pr, "clase": clase, "sha": _commit(project, head),
            "tree": git(project, "rev-parse", f"{head}^{{tree}}"),
            "etapa": "entrega", "modo": "incremental", "resultado": "ok",
            "tests": None, "fallos": [], "motivo": "sin gate_entrega",
            **({"gate_base": gate_base} if gate_base else {}), **({"sha_dev": sha_dev} if sha_dev else {})})
        return head
    _, base_sha, modulos = seleccion
    print(f"[gate-seleccion] incremental sobre {base_sha[:12]}: {' '.join(modulos)}")
    return _gate_incremental(project, head, modulos, base_sha, **comun)


# POLITICA-TESTS §2 (v1 solo avisa): el gate puede declarar un JUnit
# (`junit = "reports/junit.xml"` en .agent-relay/proyecto.toml). Se lee en este chokepoint
# con el lector único de los fallos; solo avisa, nunca cambia el veredicto.


def _politica_tests(project: str, temporal: str):
    """Lee el JUnit declarado antes de retirar el temporal y lo avisa por stdout.

    Devuelve (resumen, avisos) para la fila de gate(), o None si el proyecto
    no declara `junit`. Solo la llama `_verificar_gate` (vía `despues`);
    `_rojo_sin_fix` no la pasa: sin JUnit y sin avisos.

    La ruta la da `dw.contrato`, único lector de la configuración; una ruta
    inválida (absoluta o con `..`) lanza ValueError y el gate queda rojo.
    Con `junit = [...]` une los JUnit de cada fase (RUST-02).
    """
    import gate.boundary as frontera  # lector único del JUnit (RUST-41 R6)
    relativos = _junits(project)
    if not relativos:
        # Capacidad no declarada: `fila["sin"]` lo dice; sin aviso de ruido.
        return (None, [])
    resumen, avisos = _leer_junits(temporal, relativos, project)
    for aviso in avisos:
        sys.stdout.write(f"[politica-tests] {aviso}\n")
    return (resumen, avisos)


def _tres(resultado) -> tuple:
    """Acepta el retorno viejo de 2 y el nuevo de 3 de `_correr_en_temporal`."""
    return resultado[0], resultado[1], (resultado[2] if len(resultado) > 2 else None)


def _resumen_junit(project: str, temporal: str) -> tuple:
    """(resumen unido, avisos) sin imprimir: para corridas acotadas y de fusión."""
    import gate.boundary as frontera  # lector único del JUnit (RUST-41 R6)
    relativos = _junits(project)
    return _leer_junits(temporal, relativos, project) if relativos else (None, [])


def _correr_en_temporal(project: str, tip: str, comando: str | list, preparar=None, tope: int | None = None,
                        despues=None, extra_env=None, fases: dict | None = None):
    """Corre `comando` en un worktree temporal limpio de `tip` y lo retira.

    La hija trae la marca de la fila (SUITE-UNA-VEZ).
    `preparar(directorio)` ajusta el árbol antes de correr; devuelve el código de salida.
    Pasado el tope (argumento `tope`, o `gate_tope_s` de umbrales) mata el process group y lanza
    TopeExcedido: el gate queda rojo y nunca se guarda verde en la caché.
    `despues(temporal)` corre antes de retirar el temporal y su retorno viaja
    con el código: devuelve `(código, salida)`; con `despues` devuelve
    `(código, salida, retorno de despues)`. GATE-SALIDA-POR-HILO: la salida se
    devuelve en vez de escribirse en `sys.stdout` (global al proceso): así cada
    hilo se queda con la suya y el llamador decide si la reemite. Con `fases`,
    `fases.correr_fases` cronometra cada fase."""
    if tope is None:
        tope = _tope_gate(project)
    # Raíz corta: el aviso de 300 caracteres cita la ruta del reporte; un
    # TMPDIR largo del sistema la haría recortar (AVISOS-CORTOS).
    base = tempfile.mkdtemp(prefix="g-", dir="/tmp")
    temporal = os.path.join(base, "wt")
    tmp_suite = os.path.join(base, "tmp")  # TMPDIR-AISLADO: uno por corrida, agnóstico al lenguaje
    os.makedirs(tmp_suite, exist_ok=True)
    from gate import warm_worktree as tibio  # GATE-TIBIO: con `[estado].dependencias`, worktree reutilizado
    pila = contextlib.ExitStack()
    reutilizado = pila.enter_context(tibio.tomar(project, tip, _contrato.estado(project)[0]))
    if reutilizado:
        temporal = reutilizado
    try:
        if not reutilizado:
            git(project, "worktree", "add", "--detach", temporal, tip)
        _estado(project, temporal)
        for relativo in _junits(project):  # JUNIT-CREA-DIR: el temporal no trae el directorio de cada JUnit
            os.makedirs(os.path.join(temporal, os.path.dirname(relativo)), exist_ok=True)
        raiz = _paths.REPO  # ADAPTER-DESDE-SKILL: un script del gate que el árbol probado no trae sale de la herramienta
        _rx = r"(?<![\w./-])[\w.-]+/[\w./-]+\.(?:py|sh|js|mjs)\b"
        _rep = lambda m: m[0] if os.path.exists(os.path.join(temporal, m[0])) or not (raiz / m[0]).is_file() else str(raiz / m[0])
        comando = ([re.sub(_rx, _rep, c) for c in comando] if isinstance(comando, (list, tuple))
                   else re.sub(_rx, _rep, comando))
        if preparar:
            preparar(temporal)
        entorno = {k: os.environ[k] for k in ENTORNO_SUITE if k in os.environ}
        # BUILD-COMPARTIDO: el temporal compila contra la caché del repo, no desde cero.
        from core import build_cache
        entorno.update(build_cache.entorno_para_arbol(project, temporal))
        # TMPDIR-AISLADO: el núcleo aísla al hijo; los adapters solo traducen.
        # Las tres variables se fijan en el shell del hijo, no se heredan del
        # allowlist (así ningún control de gestión entra en el entorno).
        prefijo = " ".join(f"{k}={shlex.quote(tmp_suite)}" for k in ("TMPDIR", "TMP", "TEMP"))
        entorno.update(extra_env or {})
        # MERGE-EN-COLA: la marca de heredero solo la reenvía el hijo de la fila.
        # Viaja en el ambiente del proceso, que es único (el hijo corre como
        # `__main__`). Sin marca, `reclamar_turno` rechaza la suite completa.
        marca = "GATE_COLA_TURNO_HIJO"
        if os.environ.get(marca):
            entorno[marca] = "1"
        codigo, salida = correr_fases(
            comando,
            lambda p: _correr_con_tope(["sh", "-c", f"{prefijo} {p}"], temporal, entorno, tope),
            fases)
        junits = _junits(project)
        if codigo == 0 or any(os.path.isfile(os.path.join(temporal, j)) for j in junits):
            _estado(project, temporal, publicar=True)
        if despues is None:
            return codigo, salida
        return codigo, salida, despues(temporal)
    finally:
        if not reutilizado:
            subprocess.run(["git", "-C", project, "worktree", "unlock", temporal], capture_output=True)
            try:
                git(project, "worktree", "remove", "--force", temporal)
            except ValueError:
                pass
        shutil.rmtree(base, ignore_errors=True)
        pila.close()  # suelta la ranura del worktree tibio


# Dueño 2026-11-17: en costos el PR 118 perdió los sub-tabs que main ya tenía (base vieja) y 121 + 122,
# verdes cada uno por su lado, dejaron tsc rojo en main hasta el arreglo #125. Un head que contiene
# origin/main produce un merge con su mismo árbol: el gate del head es el gate de main.
# QTEST-2 (dueño, 2026-11-18): la debilidad típica del test escrito por IA es pasar aunque el código
# esté mal. Antes del merge, el gate se corre con la producción de la entrega revertida a la base:
# tiene que fallar. Un cambio sin comportamiento nuevo (refactor, docs) se salta con motivo explícito. ROJO-SIN-FIX-INIT: los `__init__` y `conftest` de tests son soporte, cuentan como producción.
# ROJO-POR-CONTRATO: «qué es un test» lo decide el único `tests_glob` de
# dw.contrato; ES_TEST es solo su proyección para lectores sin proyecto.
# Queda el filtro de soporte: `__init__`/`conftest` son el paquete, no tests.
from core.receipt_contract import ES_TEST  # noqa: E402  (re-export; una sola lista)
ES_SOPORTE = re.compile(r"(^|/)(__init__|conftest)\.[^/]+$")
ES_PROSA = re.compile(r"\.md$")  # ROJO-PROSA: la prosa no es producción (un solo punto, junto a ES_TEST).
SOLO_TESTS = "solo tests: sin delta de producción"  # ROJO-SOLO-TESTS: excepción automática, sin OK del dueño.


def _carga_1m():
    """Carga media de 1 min al partir, o None si no se puede leer."""
    try:
        return round(os.getloadavg()[0], 2)
    except OSError:
        return None


def _registrar_total(project: str, ticket: str | None, pr: int | None,
                     inicio: str, carga, etapas: dict,
                     resultado: str = "ok", motivo: str | None = None,
                     regate: str | None = None, globales_reuso: str | None = None) -> None:
    """Fila total de mergear: suma atribuida de sus etapas en `etapas`.

    Sin `duracion_s` a propósito: dream solo mira `duracion_s` (sanos = ok,
    atípicos = tope o sobre el umbral) y el total no es una corrida del gate:
    no debe mover el p90 ni salir atípico. El detalle por etapa va en `etapas`.

    M-132: `resultado` distingue el desenlace (ok | error, antes siempre decía
    "total") y `motivo` dice por qué no completó (punto 4: sin suites en
    mergear, todo rechazo es error/error; el head cambiado se rechaza antes,
    sin fila). En el flujo limpio no va motivo: no cambia ninguna fila sana.
    La llama solo `_merge_pr` (un solo try/finally): cubre todos los caminos.
    MERGE-SIN-REGATE: `regate` (omitido | requerido) y `motivo` (al-dia,
    sin-solapamiento, solapamiento, compartidos, conflicto, sin-gate, error)
    miden cuántos gates se ahorran: omitido solo cuando el head atrasado
    mergeó sin regate.
    """
    redondeo = {k: round(v, 6) for k, v in etapas.items()}
    fila = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "mergear-total",
        "resultado": resultado, "total_s": round(sum(redondeo.values()), 6),
        "etapas": redondeo,
        "carga_1m": carga}
    if motivo is not None:
        fila["motivo"] = motivo
    if regate is not None:
        fila["regate"] = regate
    if globales_reuso is not None:
        fila["globales_reuso"] = globales_reuso
    _registrar_gate(project, fila)


def _clasificar_total(exc: BaseException) -> tuple:
    """(resultado, motivo) de la fila mergear-total: siempre error/error (punto 4)."""
    return "error", "error"


def _destino_entrega(root: str, entry: dict) -> str:
    """Ref que recibe la entrega: la línea del pedido o main."""
    from worktree.state import line
    return f"refs/heads/{line(root, entry['linea'])['branch']}" if entry.get("linea") else MAIN


def _previa_fusion(project: str, main: str, head: str) -> tuple:
    """Chequeo previo de la fusión con `git merge-tree` (rescate M-152).

    No toca el índice ni el worktree: segundos, sin correr suites. Devuelve
    (limpia, segundos, archivos_con_conflicto). Punto 4 la usa para clasificar
    el rechazo del PR atrasado en mergear (con conflicto → reubicar; limpio →
    re-registra); punto 7.1 la usa igual en registrar-pr, pero el limpio de
    una línea se auto-sincroniza en vez de rechazarse.
    """
    t0 = time.monotonic()
    proc = subprocess.run(
        ["git", "-C", project, "merge-tree", "--write-tree", "--no-messages",
         "--name-only", main, head],
        capture_output=True, text=True)
    duracion = time.monotonic() - t0
    if proc.returncode == 0:
        return True, duracion, []
    if proc.returncode == 1:
        archivos = [l for l in proc.stdout.splitlines()[1:] if l.strip()]
        return False, duracion, archivos
    raise ValueError(f"no se pudo pre-chequear la fusión ({(proc.stderr or '').strip()}); "
                     "no se mergeó")


class HeadMovido(Exception):
    """El head registrado de la PR cambió durante el gate."""


def verificar_head(pedido: dict, *, actual: str | None = None) -> None:
    """Si el PR ya no está en el head registrado, deja fila `reemplazado` y corta.

    `registrado` es el sha gateado del pedido; `actual`, el observado en esta
    fase o el que se pasa tras la suite (sin consultar de nuevo). Solo aplica al
    registro. El cupo lo libera el `con_turno` del llamador; la fila no es rojo
    ni cuenta como devolución en pulso (`etapa: reemplazado` no es entrega).
    La decisión pura vive en `relay gate --payload-json` (`repite.revisar`);
    el `tree`, la fila y el corte siguen aquí.
    """
    registrado = pedido.get("sha") or (pedido.get("observado") or {}).get("pr_head")
    actual = actual or (pedido.get("observado") or {}).get("pr_head")
    pr = pedido.get("pr")
    if pr is None or not registrado or not actual or actual == registrado:
        return
    fila_datos = _llamar({"op": "repite.revisar", "registrado": registrado,
                          "actual": actual, "pr": pr,
                          "tree": git(pedido["project"], "rev-parse", f"{registrado}^{{tree}}")})["fila"]
    if fila_datos is None:
        return
    fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
            "proyecto": os.path.basename(os.path.abspath(pedido["project"])),
            "ticket": pedido.get("ticket"), "pr": pr, **fila_datos}
    _registrar_gate(pedido["project"], fila)
    raise HeadMovido(f"el head del PR #{pr} cambió durante el gate "
                     f"({registrado[:12]} → {actual[:12]}); no se registra")


def _tests_del_pr(project: str, base: str, head: str) -> list:
    """Rutas de test que el PR agrega o modifica y existen en el head.

    `--diff-filter=AM`: un test borrado no se puede correr. `--no-renames`
    para un solo diff neto (igual que `_candados_borrados`).
    """
    from core import receipt_contract as contrato
    diff = git(project, "diff", "--name-only", "--no-renames", "--diff-filter=AM",
               f"{base}...{head}").splitlines()
    candidatos = sorted(p for p in diff
                        if contrato.es_test(project, p) and not ES_SOPORTE.search(p))
    if not candidatos:
        return []
    en_head = set(git(project, "ls-tree", "-r", "--name-only", head).splitlines())
    return [p for p in candidatos if p in en_head]


def _solo_prosa(project: str, base: str, head: str) -> bool:
    """True si el diff base..head solo toca prosa (.md)."""
    cambiados = [l.strip() for l in git(project, "diff", "--name-only", "--no-renames", f"{base}...{head}").splitlines()
                 if l.strip()]
    return bool(cambiados) and all(ES_PROSA.search(p) for p in cambiados)


def _fila_rojo(project: str, ticket: str | None, pr: int | None, inicio: str,
               carga, duracion: float, resultado: str, motivo: str | None = None, *,
               base: str | None = None, head: str | None = None,
               cache: str | None = None) -> None:
    """Fila `rojo-sin-fix`: siempre trae `base`, `head` y `cache` (ROJO-REUSO).

    `cache` es "exacta" (el par ya corrió), "reuso" (veredicto de otro par
    cuyo main avanzó sin tocar el PR) o None (se corrió de verdad).
    """
    fila: dict = {
        "inicio": inicio,
        "proyecto": os.path.basename(os.path.abspath(project)),
        "ticket": ticket, "pr": pr, "etapa": "rojo-sin-fix",
        "duracion_s": round(duracion),
        "resultado": resultado, "carga_1m": carga,
        "base": base, "head": head, "cache": cache}
    if motivo is not None:
        fila["motivo"] = motivo
    _registrar_gate(project, fila)


def _rojo_sin_fix(project: str, base: str, head: str, *, ticket: str | None = None,
                  pr: int | None = None, sin_rojo: str | None = None) -> str | None:
    """Rojo acotado en `registrar-pr` (ROJO-EN-REGISTRO): solo tests del PR, sobre la base.

    Con un test que falla sin el fix detecta; caché por (base, head) y un registro
    por head (`.sesiones/rojo-<sha12>.lock`). ROJO-REUSO: (B0,H0) vale para (B1,H1)
    si los tests no cambiaron y main avanzó sin tocar el PR (M ∩ P = ∅).
    Devuelve None (detecta) o el motivo de excepción (--sin-rojo en registrar-pr).
    Sin tests, si nada falla, si no carga o si corrió 0 tests (QTEST-4), rechaza;
    un tope deja fila y rechaza (fail-closed). La prosa no corre el rojo y devuelve
    None sin fila; un PR solo de tests declarados devuelve `SOLO_TESTS`.
    """
    motivo = (sin_rojo or "").strip() or None
    base = _commit(project, base)
    head = _commit(project, head)
    if motivo is None and "tests_glob" in _contrato.leer(project):
        cambiados = [l.strip() for l in git(project, "diff", "--name-only", "--no-renames", f"{base}...{head}").splitlines() if l.strip()]
        if cambiados and all(_contrato.es_test(project, p) for p in cambiados):
            return SOLO_TESTS  # ROJO-SOLO-TESTS: camino de la prosa, sin clasificador nuevo
    listo, respuesta = _responde_cache_rojo(project, base, head, ticket=ticket, pr=pr, motivo=motivo)
    if listo:
        return respuesta
    _tomar_candado_rojo(project, head)
    try:
        listo, respuesta = _responde_cache_rojo(project, base, head, ticket=ticket, pr=pr, motivo=motivo)
        if listo:
            return respuesta
        return _correr_rojo_sin_fix(project, base, head, ticket=ticket, pr=pr, sin_rojo=motivo)
    finally:
        _soltar_candado_rojo(project, head)


def _candados_borrados(project: str, head: str, candados_ok: str | None = None) -> str | None:
    """El diff neto merge-base..head no debe borrar aserciones sin motivo (CANDADOS-GATE, M-344).

    La base la calcula esta función (tres puntos contra origin/main): lo que
    trae la sincronización no cuenta. Sin motivo y con borrados, rechaza.
    El escaneo puro lo sirve `relay gate` (`candado.escanear`,
    `candado.resumir`); la base y el diff siguen aquí.
    """
    motivo = (candados_ok or "").strip()
    main = git(project, "rev-parse", refmain.REF)
    base = git(project, "merge-base", main, _commit(project, head))
    try:
        diff = git(project, "diff", "--unified=3", base, _commit(project, head), "--")
    except Exception:
        diff = ""
    pruebas = _contrato.pruebas_en_diff(diff, project)
    hallados = (_llamar({"op": "candado.escanear", "diff": diff,
                         "referencia": _commit(project, head),
                         "pruebas": pruebas})["hallados"] if pruebas else [])
    borrados = [(h["referencia"], h["ruta"], h["linea"]) for h in hallados]
    if borrados and not motivo:
        texto = _llamar({"op": "candado.resumir",
                         "hallados": [{"referencia": ref, "ruta": ruta, "linea": linea}
                                      for ref, ruta, linea in borrados],
                         "archivos": 3})["texto"]
        raise ValueError(f"candados: el PR borra {texto} sin justificación. "
                         'Si la baja es intencional (refactor, limpieza, cambio de comportamiento), '
                         'repite con --candados-ok "<motivo>" y el motivo queda en el recibo')
    return motivo or None


def _traer_revision(project: str, number: int, head: str) -> None:
    """Si el head no está local, trae pull/N/head (el PR existe en origin aunque este clon no lo tenga)."""
    try:
        _commit(project, head)
    except ValueError:
        git(project, "fetch", "origin", f"pull/{number}/head")

def main(argv=None) -> int:
    """El puente de una línea llama a main(argv) al correr como script."""
    return 0
