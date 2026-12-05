"""Candados CUPO-REAL (dueño 2026-11-23): el aviso cuenta el cupo real.

Causa 1: un pedido sin `harness` se resolvía según el orden de importación
(`PROPIO` se congelaba al importar; sin config, `ValueError` al importar →
`desconocido` → cuenta para el cupo en `check` pero no en el lanzador).
Causa 2: el tope de un dev por PM («PM ocupado» en `lanzables`,
`ocupados` en `_pms_libres`) frenaba el paralelismo en ~4 devs en vez de
`MAX_GLOBAL` (la skill ya dice «at most 10 devs per machine, no per-PM cap»).

- el núcleo resuelve el harness por defecto igual en cualquier proceso;
- `lanzables` y el lanzador dan el mismo número de activos (un test, los dos);
- un PM con un dev corriendo tiene lanzable con motivo None;
- con MAX_GLOBAL vivos, «sin cupo».
"""
import ast
import datetime
import json
import os
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.join(HERE, "..")

import launcher.launch as lanzar  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 23, 12, 0, tzinfo=TZ)
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


def _raiz(release=True):
    return os.path.normpath(os.path.join(SCRIPTS, "..")) if release else SCRIPTS


@integracion
@lento('lanzables va al binario real (el gather no tiene doble unitario)')
class CupoRealTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        with open(os.path.join(self.gestion, "epic-Q", "STATUS.md"), "w",
                  encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + CABECERA)
        with open(os.path.join(self.root, ".pm-sessions.json"), "w",
                  encoding="utf-8") as f:
            json.dump({"PM-a": {"id": "ses-A", "harness": "opencode"}}, f)
        self.vivos = set()
        self._puerto_real = lanzar._puerto
        parche = mock.patch.object(lanzar, "_puerto", side_effect=self._puerto)
        parche.start()
        self.addCleanup(parche.stop)

    def _puerto(self, pedido, root, **opciones):
        """Doble del puerto: lo vivo lo decide el test; harness raro no existe."""
        nombre = pedido.get("harness") or lanzar.propio()
        if nombre != "opencode":
            raise LookupError(f"sin puerto para {nombre!r}")
        doble = mock.Mock()
        doble.activas.side_effect = (
            lambda _root, entradas: [e for e in entradas
                                     if e.get("session") in self.vivos])
        return doble

    def fila(self, ticket, lane="pm/a", estado="pending 2026-11-23",
             updated="2026-11-23"):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, encoding="utf-8") as f:
            texto = f.read()
        with open(status, "w", encoding="utf-8") as f:
            f.write(texto + f"| {ticket} algo | {lane} | - | {estado} "
                    + f"| - | - | {updated} |\n")

    def ticket(self, ticket, archivos):
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(f"# {ticket}\n\n## Files\n"
                    + "".join(f"- `{a}`\n" for a in archivos))

    def registro(self, pid, sid, harness=None, **extra):
        entry = {"id": pid, "pm": "PM-a", "ticket": "T-" + pid,
                 "session": sid, "title": f"dev T-{pid} [{pid}]"}
        if harness is not None:
            entry["harness"] = harness
        entry.update(extra)
        with open(os.path.join(self.root, ".lanzar", "log"), "a",
                  encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")
        return entry

    def test_harness_por_defecto_una_sola_fuente(self):
        # El valor vive en el núcleo y el adapter ya no lo inyecta: un pedido
        # sin `harness` resuelve igual haya o no importación previa del adapter.
        self.assertEqual(lanzar.propio(), "opencode")
        adapter = os.path.normpath(os.path.join(SCRIPTS, "..", "adapters",
                                                "opencode", "lanzar.py"))
        with open(adapter, encoding="utf-8") as f:
            arbol = ast.parse(f.read(), filename=adapter)
        inyecciones = [n for n in ast.walk(arbol)
                       if isinstance(n, ast.Attribute) and n.attr == "PROPIO"]
        redefiniciones = [n for n in ast.walk(arbol)
                          if isinstance(n, ast.FunctionDef) and n.name == "propio"]
        self.assertEqual(inyecciones, [],
                         "el adapter no toca PROPIO: la fuente única es el núcleo")
        self.assertEqual(redefiniciones, [],
                         "el adapter no redefine propio: la fuente única es el núcleo")
        # Sin importar ningún adapter, el pedido sin harness llega al puerto
        # de opencode (antes: ValueError → desconocido → cupo fantasma).
        try:
            puerto = self._puerto_real({"id": "x"}, self.root)
        except Exception as exc:  # pragma: no cover - rojo si regresa
            self.fail(f"pedido sin harness no resuelve puerto: {exc!r}")
        self.assertIn("opencode", type(puerto).__module__)

    def test_lanzables_y_lanzador_mismo_numero_de_activos(self):
        # Un solo test llama a los dos contadores sobre la misma cola: el
        # vivo, el muerto, el entregado y el de harness inexistente (fail-closed
        # cuenta para el cupo en ambos).
        self.registro("e1", "s1")  # vivo según el doble
        self.registro("e2", "s2")  # muerto según el doble
        self.registro("e3", "s3", harness="opencode")  # entregado
        with open(os.path.join(self.root, ".lanzar", "e3.delivery"), "w",
                  encoding="utf-8") as f:
            json.dump({"id": "e3", "status": "delivered"}, f)
        self.registro("e4", "s4", harness="inexistente-jamas")
        self.vivos = {"s1"}
        import board.launchable as lanzables
        por_el_cupo, activos = wake_nucleo.vivos_en(self.root)
        self.assertEqual(por_el_cupo, 2)  # e1 vivo + e4 desconocido
        self.assertEqual({e["id"] for e in activos}, {"e1", "e4"})

    def test_pm_con_dev_corriendo_tiene_lanzable(self):
        # Sin tope por PM: el dev en vuelo no bloquea el ticket siguiente.
        self.fila("QQ-1")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.ticket("QQ-9", ["scripts/z.py"])
        self.registro("p1", "ses-viva")
        self.vivos = {"ses-viva"}
        import board.launchable as lanzables
        motivos = {r["ticket"]: r["motivo"]
                   for r in lanzables.lanzables(self.gestion)}
        self.assertIsNone(motivos["QQ-1"])
        self.assertNotIn("PM ocupado", set(motivos.values()))

    def test_tope_global_sigue_frenando(self):
        # MAX_GLOBAL vivos (sin tope por PM en el medio): «sin cupo».
        self.fila("QQ-1")
        self.ticket("QQ-1", ["scripts/a.py"])
        for i in range(wake_nucleo.MAX_GLOBAL):
            self.registro(f"p{i}", f"s{i}")
        self.vivos = {f"s{i}" for i in range(wake_nucleo.MAX_GLOBAL)}
        import board.launchable as lanzables
        self.assertEqual(lanzables.lanzables(self.gestion)[0]["motivo"],
                         "sin cupo")


@integracion
@lento('proceso Python limpio y DB sqlite reales: el estado del intérprete decide el cupo')
class CupoRealProcesoLimpioTest(unittest.TestCase):
    """El candado rojo-sin-fix: en un proceso que jamás importó el adapter,
    un pedido sin `harness` y sin sesión viva no cuenta para el cupo.

    Sin el fix (`PROPIO` resuelto al importar) el mismo proceso da
    `desconocido` y el pedido cuenta (rojo); con el fix `propio()` lee la
    config al usarse, resuelve el puerto de opencode contra la base y el
    pedido muerto queda `terminal` (verde).
    """

    SONDA = """
import json, sys
sys.path.insert(0, {scripts!r})
from wakeup.wake_loop import estado_pedido, vivo_para  # puente retirado: el destino
with open({entrada!r}, encoding="utf-8") as f:
    entry = json.load(f)
estado = estado_pedido(entry, {root!r}, db_path={db!r})
print(estado)
print(vivo_para(estado, cupo=True))
"""

    def _correr_sonda(self, sonda):
        """Lanza la sonda en un proceso limpio, fuera del cuerpo del test (T1)."""
        return subprocess.run([sys.executable, "-c", sonda], capture_output=True,
                              text=True, timeout=120)

    def test_pedido_sin_harness_muerto_no_cuenta_sin_adapter(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        root = os.path.join(tmp.name, "inbox")
        qdir = os.path.join(root, ".lanzar")
        os.makedirs(qdir)
        entry = {"id": "p-viejo", "pm": "PM-a", "ticket": "T-viejo",
                 "session": "ses-muerta", "title": "dev T-viejo [p-viejo]",
                 "status": "launching"}
        with open(os.path.join(qdir, "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps(entry) + "\n")
        with open(os.path.join(tmp.name, "entrada.json"), "w",
                  encoding="utf-8") as f:
            json.dump(entry, f)
        db = os.path.join(tmp.name, "opencode.db")
        cone = sqlite3.connect(db)
        cone.execute("CREATE TABLE session_v2 (id TEXT PRIMARY KEY, "
                     "time_busy INTEGER, time_idle INTEGER)")
        cone.execute("INSERT INTO session_v2 VALUES ('ses-muerta', 0, 5)")
        cone.commit()
        cone.close()
        sonda = self.SONDA.format(scripts=os.path.abspath(SCRIPTS),
                                 entrada=os.path.join(tmp.name, "entrada.json"),
                                 root=root, db=db)
        out = self._correr_sonda(sonda)
        self.assertEqual(out.returncode, 0, out.stderr)
        estado, cuenta = out.stdout.strip().splitlines()[-2:]
        self.assertEqual(estado, "terminal")
        self.assertEqual(cuenta, "False")


class DeudaTWakeupTest(unittest.TestCase):
    """Candado 1 del ticket: la deuda T de los 6 archivos de wakeup está saldada."""

    def test_frontera_sin_deuda_ni_violaciones_t_en_wakeup(self):
        # Higiene del repo, no comportamiento (familia de
        # `test_cabeceras_sin_path_ni_modules`). Sin sys.path/sys.modules en la
        # cabecera: stdlib y rutas del árbol, resueltas aquí en el cuerpo.
        import importlib.util
        from pathlib import Path

        raiz = Path(__file__).resolve().parents[4]
        tabla = raiz / "scripts" / "frontera.txt"
        nombres = (
            "test_cupo_real.py", "test_despertar.py", "test_driver_claude.py",
            "test_reap_solape.py", "test_t_sesion.py", "test_tick_modulo_unico.py",
        )
        lineas_t = [linea for linea in tabla.read_text(encoding="utf-8").splitlines()
                    if linea.startswith("T") and any(n in linea for n in nombres)]
        espec = importlib.util.spec_from_file_location(
            "_frontera_wakeup", str(raiz / "scripts/gate/boundary.py"))
        frontera = importlib.util.module_from_spec(espec)
        espec.loader.exec_module(frontera)
        violaciones = set()
        for nombre in nombres:
            ruta = raiz / "scripts" / "tests" / "integration" / "wakeup" / nombre
            rel = ruta.relative_to(raiz).as_posix()
            violaciones |= {v for v in frontera._violaciones_test(rel, ruta)
                            if v[0] in ("T1", "T2", "T3")}
        self.assertEqual(
            (len(lineas_t), len(violaciones)), (0, 0),
            "candado 1: %d líneas T en frontera.txt y %d violaciones T1/T2/T3 "
            "en wakeup/" % (len(lineas_t), len(violaciones)))


if __name__ == "__main__":
    unittest.main()
