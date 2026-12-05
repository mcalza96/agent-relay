"""Candados EJEC-DP: la lista de lanzables vive en el `diagnostico`.

(RUST-32 R4: el resumen por buzón de PM parado/ATASCO, la vigilancia
STOP/quietud, el enjambre y el aviso `[oportunidades]` se retiraron con
`_diagnostico_buzon`, `state_notices`, `vigil_alarms`, `watch` y
`_oportunidades`. La escalación vive en `al_dueno.escala` + `relay avisos
pasar` (cubierta por `test_escala_dueno.py` y `una_vez.rs`), la proyección
en `board.pending` y el aviso corto de registrar-pr en
`test_avisos_cortos.py`. Ver §R4 del reporte.)
"""
import datetime
import json
import os
import sqlite3
import tempfile
import unittest
from unittest import mock

from integracion import integracion  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
# adapters/opencode al frente: `lanzar` es el núcleo parcheado por el adapter,
# no el de scripts/ (que no define `_reconcile_claims` y rompe módulos después).
import launcher.launch as lanzar  # noqa: E402
import unit.messaging.test_inbox as test_inbox  # noqa: E402  (doble del puerto; test_inbox se movió a unit/messaging/)
import worktree_fixture  # noqa: E402

TZ = datetime.timezone(datetime.timedelta(hours=-3))
HOY = datetime.datetime(2026, 11, 19, 12, 0, tzinfo=TZ)


def tc_ago(minutes):
    return int(HOY.timestamp() * 1000 - minutes * 60000)


def make_db(path, sessions):
    """sessions: [(sid, tc_ms|None, busy, idle)]."""
    db = sqlite3.connect(path)
    db.executescript(
        "create table session_v2 (id text, parent_id text, directory text, time_archived int,"
        " time_busy int, time_idle int);"
        "create table session_message (session_id text, type text, time_created int, data text);")
    for sid, tc, busy, idle in sessions:
        db.execute("insert into session_v2 values (?,?,?,null,?,?)",
                   (sid, None, "/tmp", busy, idle))
    for sid, tc, _, _ in sessions:
        if tc is not None:
            db.execute("insert into session_message values (?,'assistant',?,?)",
                       (sid, tc, '{"a":1}'))
    db.commit()
    db.close()


STATUS_HEAD = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
               "|---|---|---|---|---|---|---|\n")


class DPTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        with open(os.path.join(self.gestion, "epic-Q", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS_HEAD
                    + "| QQ-0 base | pm/a | — | closed 2026-11-19 | — | — | 2026-11-19 |\n")
        self.db = os.path.join(self.tmp.name, "opencode.db")
        test_inbox.patch_puerto(self, self.db)
        # PEDIDO-SIN-RECIBO: sin recibo solo cuenta si el dev sigue vivo según
        # el cupo. Los lanzamientos de este fixture son devs vivos (doble del
        # puerto), para que el choque de línea abierta siga siendo el caso vivo;
        # un dev muerto sin recibo se prueba en test_pedido_sin_recibo.
        doble = mock.Mock()
        doble.activas.side_effect = lambda _root, entradas: list(entradas)
        parche = mock.patch.object(lanzar, "_puerto", return_value=doble)
        parche.start()
        self.addCleanup(parche.stop)

    def tearDown(self):
        self.tmp.cleanup()

    # --- lanzables (PO-PROACTIVO): la lista vive en `diagnostico` ---
    def diagnostico(self):
        return inbox.diagnostico(self.root, today=HOY, db_path=self.db)

    def _status_lanzables(self):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS_HEAD
                    + "| QQ-0 base | pm/a | — | closed 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-1 libre | pm/a | QQ-0 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-2 atada | pm/a | QQ-9 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-9 abierta | pm/a | — | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-3 linea | pm/a | — | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-4 choque | pm/a | QQ-0 | open 2026-11-19 | — | — | 2026-11-19 |\n"
                    + "| QQ-5 sinfiles | pm/a | QQ-0 | pending 2026-11-19 | — | — | 2026-11-19 |\n")

    def linea_abierta(self, ticket, linea):
        """Linea abierta con pedido vivo (doble del puerto): la fuente del solape."""
        os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
        with open(os.path.join(self.root, ".lineas", linea + ".json"), "w",
                  encoding="utf-8") as f:
            json.dump({"linea": linea, "pm": "PM-a", "branch": "pm/" + linea,
                       "status": "open"}, f)
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps({"id": "ped-" + ticket, "pm": "PM-a", "ticket": ticket,
                                "session": "ses-" + ticket, "status": "pending",
                                "linea": linea}) + "\n")

    def _ticket(self, ticket, files=None):
        cuerpo = f"# {ticket}\n\nEpic Q · Depends on: —\n"
        if files is None:
            cuerpo += "\n## Tasks\n\nNada.\n"
        elif not files:
            cuerpo += "\n## Files\n\nSin archivos (prosa, no rutas).\n"
        else:
            cuerpo += "\n## Files\n\n" + "".join(f"- `{p}`.\n" for p in files)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                   "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def test_lanzables_libre_listado_y_dep_no(self):
        self._status_lanzables()
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self._ticket("QQ-1", ["scripts/a.py"])
        self._ticket("QQ-2", ["scripts/b.py"])
        self._ticket("QQ-3", ["scripts/x.py"])
        self._ticket("QQ-4", ["scripts/x.py"])
        self._ticket("QQ-5", [])
        self.linea_abierta("QQ-3", "l-3")
        lineas, _ = self.diagnostico()
        texto = "\n".join(lineas)
        self.assertIn("lanzable: QQ-1", texto)  # dep cerrada
        self.assertNotIn("QQ-2", texto)  # depende de QQ-9 abierta
        # (RUST-32 R4: el comando de lanzar, «sin archivos declarados», el
        # choque por línea y el aviso `[oportunidades]` al PO se retiraron con
        # `_oportunidades`; la proyección vive en `board.pending`. Ver §R4.)


@integracion
@worktree_fixture.lento('diagnóstico end-to-end: cada pasada invoca el binario `relay avisos pasar`')
class OportunidadesTest(unittest.TestCase):
    """Candados PO-PROACTIVO (RUST-32 R4): la lista de lanzables vive en el
    `diagnostico` (el aviso `[oportunidades]` se retiró; ver §R4)."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "g")
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(self.root)
        os.makedirs(os.path.join(self.gestion, "epic-Q", "tickets"))
        with open(os.path.join(self.gestion, "epic-Q", "STATUS.md"), "w", encoding="utf-8") as f:
            f.write("# STATUS Q\n\n" + STATUS_HEAD
                    + "| QQ-0 base | pm/a | - | closed 2026-11-19 | - | - | 2026-11-19 |\n")
        self.db = os.path.join(self.tmp.name, "opencode.db")
        test_inbox.patch_puerto(self, self.db)

    def tearDown(self):
        self.tmp.cleanup()

    def fila(self, ticket, lane="pm/a", dep="-", estado="pending 2026-11-19",
             updated="2026-11-19"):
        status = os.path.join(self.gestion, "epic-Q", "STATUS.md")
        with open(status, encoding="utf-8") as f:
            texto = f.read()
        with open(status, "w", encoding="utf-8") as f:
            f.write(texto + f"| {ticket} algo | {lane} | {dep} | {estado} "
                    + f"| - | - | {updated} |\n")

    def ticket(self, ticket, files=None):
        cuerpo = f"# {ticket}\n\nEpic Q\n"
        if files is None:
            cuerpo += "\n## Tasks\n\nNada.\n"
        elif not files:
            cuerpo += "\n## Files\n\nSin archivos (prosa, no rutas).\n"
        else:
            cuerpo += "\n## Files\n" + "".join(f"- `{p}`.\n" for p in files)
        with open(os.path.join(self.gestion, "epic-Q", "tickets", ticket + ".md"),
                  "w", encoding="utf-8") as f:
            f.write(cuerpo)

    def diagnostico(self):
        return inbox.diagnostico(self.root, today=HOY, db_path=self.db)

    def registro(self, **pms):
        with open(os.path.join(self.root, ".pm-sessions.json"), "w", encoding="utf-8") as f:
            json.dump({pm: {"id": sid, "harness": "opencode"} for pm, sid in pms.items()}, f)

    def entrega(self, did, pm, ticket, pr=None, hace_min=40, linea=None):
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        registro = {"id": did, "pm": pm, "ticket": ticket}
        if linea is not None:
            registro["linea"] = linea
        with open(os.path.join(self.root, ".lanzar", "log"), "a", encoding="utf-8") as f:
            f.write(json.dumps(registro) + "\n")
        datos = {"id": did, "status": "delivered"}
        if pr is not None:
            datos.update(pr=pr, pr_head="abc123")
        path = os.path.join(self.root, ".lanzar", did + ".delivery")
        with open(path, "w", encoding="utf-8") as f:
            json.dump(datos, f)
        viejo = HOY.timestamp() - hace_min * 60
        os.utime(path, (viejo, viejo))
        if linea is not None:
            os.makedirs(os.path.join(self.root, ".lineas"), exist_ok=True)
            with open(os.path.join(self.root, ".lineas", linea + ".json"), "w",
                      encoding="utf-8") as f:
                json.dump({"linea": linea, "pm": pm, "branch": "pm/" + linea,
                           "status": "open"}, f)

    def test_pm_con_pr_registrado_sigue_libre(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.entrega("QQ-9--PM-a--20261119120000-1", "PM-a", "QQ-9", pr=5)
        lineas, _ = self.diagnostico()
        self.assertTrue(any("lanzable: QQ-1" in line for line in lineas))

    def test_pm_con_pr_registrado_bloquea_choque_con_sus_archivos(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.ticket("QQ-9", ["scripts/a.py"])
        self.entrega("QQ-9--PM-a--20261119120000-1", "PM-a", "QQ-9", linea="l-9")
        lineas, _ = self.diagnostico()
        self.assertFalse(any("lanzable: QQ-1" in line for line in lineas))

    def test_pm_con_dev_corriendo_sigue_lanzable(self):
        inbox.send(self.root, "PM-a", "PO", '[aviso] hola', "2026-11-19 10:00 -0300")
        self.fila("QQ-1", estado="open 2026-11-19", dep="QQ-0")
        self.ticket("QQ-1", ["scripts/a.py"])
        self.registro(**{"PM-a": "ses-A"})
        make_db(self.db, [("ses-A", tc_ago(2), 5, 1)])
        os.makedirs(os.path.join(self.root, ".lanzar"), exist_ok=True)
        with open(os.path.join(self.root, ".lanzar", "log"), "w", encoding="utf-8") as f:
            f.write(json.dumps({"pm": "PM-a", "ticket": "QQ-1",
                                "session": "ses-A"}) + "\n")
        lineas, _ = self.diagnostico()
        # CUPO-REAL (dueño 2026-11-23): sin tope por PM, el dev en vuelo no
        # bloquea el ticket siguiente (antes: no era lanzable).
        self.assertTrue(any("lanzable: QQ-1" in line for line in lineas))


class DeudaTLauncherTest(unittest.TestCase):
    """Candado 1 del ticket: la deuda T de los 7 archivos de launcher está saldada."""

    def test_frontera_sin_deuda_ni_violaciones_t_en_launcher(self):
        # Higiene del repo, no comportamiento (familia de
        # `test_cabeceras_sin_path_ni_modules`). Sin sys.path/sys.modules en la
        # cabecera: stdlib y rutas del árbol, resueltas aquí en el cuerpo.
        import importlib.util
        from pathlib import Path

        raiz = Path(__file__).resolve().parents[4]
        tabla = raiz / "scripts" / "frontera.txt"
        nombres = {
            "test_carga_maquina.py",
            "test_ejec_dp.py",
            "test_lanzar.py",
            "test_lanzar_auto.py",
            "test_lanzar_puerto.py",
            "test_lanzar_sesion.py",
            "test_lanzar_sin_guard.py",
        }
        lineas_t = [linea for linea in tabla.read_text(encoding="utf-8").splitlines()
                    if linea.startswith("T") and any(n in linea for n in nombres)]
        espec = importlib.util.spec_from_file_location(
            "_frontera_launcher", str(raiz / "scripts/gate/boundary.py"))
        frontera = importlib.util.module_from_spec(espec)
        espec.loader.exec_module(frontera)
        violaciones = set()
        for nombre in sorted(nombres):
            for ruta in (raiz / "scripts" / "tests").rglob(nombre):
                rel = ruta.relative_to(raiz).as_posix()
                violaciones |= {v for v in frontera._violaciones_test(rel, ruta)
                                if v[0] in ("T1", "T2", "T3")}
        self.assertEqual(
            (len(lineas_t), len(violaciones)), (0, 0),
            "candado 1: %d líneas T en frontera.txt y %d violaciones T1/T2/T3 "
            "en los 7 archivos de launcher" % (len(lineas_t), len(violaciones)))


if __name__ == "__main__":
    unittest.main()
