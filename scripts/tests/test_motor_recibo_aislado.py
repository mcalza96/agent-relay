"""MOTOR-RECIBO-AISLADO: un recibo que falla no corta la pasada; sin destino no se integra.

Once candados con dobles: `nucleo._entry` parchado, `lineas.integrate` doblado y
ningún git real salvo el candado 6 (repo temporal con commit en origin/main).
Sin red, sin harness y sin checkout operativo.
"""
import json
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import core.consumer as consumidor  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.status as estado_tablero  # noqa: E402 (bridge: patched by name, D-329)
import worktree.engine as motor  # noqa: E402
from worktree import close as cierre; from worktree import lines as lineas; from worktree import engine_integrate as motor_integrar; from worktree import state as nucleo  # noqa: E402
from integracion import integracion  # noqa: E402
import worktree_fixture  # noqa: E402
from worktree_fixture import lento  # noqa: E402

A = "A-1--PM-test--001"
B = "B-1--PM-test--002"
SHA = "a" * 40


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.root = str(base / "gestion" / "inbox")
        (Path(self.root) / ".lanzar").mkdir(parents=True)
        (Path(self.root) / ".lineas").mkdir()
        self.gestion = str(base / "gestion")
        self.project = base / "proj"
        (self.project / ".agent-relay").mkdir(parents=True)
        (self.project / ".agent-relay" / "proyecto.toml").write_text("motor = true\n")
        self.vivo = base / "linea-viva"
        self.vivo.mkdir()
        self.muerto = base / "linea-muerta"  # nunca se crea
        self.entries = {}
        self.addCleanup(patch.stopall)
        entrada = lambda root, rid: dict(self.entries[rid])
        patch.object(nucleo, "_entry", side_effect=entrada).start()
        patch.object(lineas, "_entry", side_effect=entrada).start()
        patch.object(motor, "despertar").start()
        self.integrate_real = lineas.integrate
        self.integra = patch.object(lineas, "integrate",
                                    side_effect=self._integra_doble).start()

    def entry(self, pid, **campos):
        base = {"id": pid, "pm": "PO", "ticket": "T-" + pid[0],
                "project": str(self.project), "gestion": self.gestion,
                "branch": "dev/" + pid, "base": "b" * 40,
                "session": "ses-" + pid, "directory": str(self.project / ("wt-" + pid))}
        return dict(base, **campos)

    def _integra_doble(self, root, rid, db):
        path = nucleo.receipt(root, rid)
        data = json.loads(path.read_text())
        data["linea_integrada"] = "c" * 40
        inbox.write_request(str(path), data)
        return data

    def _cerrar(self, root, pid, sha, db):
        path = nucleo.receipt(root, pid)
        data = json.loads(path.read_text())
        data.update(status="closed", verified=sha)
        inbox.write_request(str(path), data)
        return data

    def recibo(self, pid, **campos):
        data = dict({"id": pid, "project": str(self.project), "status": "delivered",
                     "commit": SHA}, **campos)
        inbox.write_request(str(nucleo.receipt(self.root, pid)), data)

    def leer(self, pid):
        return json.loads(nucleo.receipt(self.root, pid).read_text())

    def encargos(self):
        path = Path(inbox.path_of(self.root, "PO"))
        return [m.text for m in inbox.parse(path.read_text())
                if m.text.startswith("[encargo]")] if path.exists() else []

    def linea(self, nombre, directory, status=None):
        data = {"id": "linea-" + nombre, "linea": nombre, "pm": "PO",
                "project": str(self.project), "branch": "pm/" + nombre,
                "base": "b" * 40, "gestion": self.gestion, "directory": str(directory)}
        if status:
            data["status"] = status
        (Path(self.root) / ".lineas" / (nombre + ".json")).write_text(json.dumps(data))

    def reglas(self, sufijo, *modulos):
        directorio = Path(self.tmp.name) / ("reglas-" + sufijo)
        directorio.mkdir()
        for nombre, texto in modulos:
            (directorio / ("motor_" + nombre + ".py")).write_text(textwrap.dedent(texto))
        return str(directorio)

    def tablero(self, estado):
        carpeta = Path(self.gestion) / "epic-x"
        carpeta.mkdir(exist_ok=True)
        (carpeta / "STATUS.md").write_text(
            "| Ticket | Linea | PR | State | Notas |\n|---|---|---|---|---|\n"
            f"| T-A x | VIVA | — | {estado} 2026-11-21 | — |\n")


SEGUNDO = """
    ORDEN = 10
    def aplica(root, entry, data):
        return data["id"].startswith("B-")
    def avanzar(root, entry, data):
        with open({marca!r}, "a") as f: f.write("x")
"""


class MotorReciboAisladoTest(Base):
    def test_1_recibo_sin_worktree_no_corta_la_pasada(self):
        self.entries[A] = self.entry(A, linea="MUERTA")
        self.entries[B] = self.entry(B, linea="VIVA")
        self.linea("MUERTA", self.muerto, status="closed")
        self.linea("VIVA", self.vivo)
        self.recibo(A)
        self.recibo(B)
        patch.object(lineas, "_idle").start()
        patch.object(lineas, "_pr_de_linea", return_value=None).start()
        patch.object(motor_integrar, "_commit", return_value=SHA).start()
        patch.object(motor_integrar, "_ancestor", return_value=True).start()

        def git_doble(repo, *args):
            if str(self.muerto) in str(repo):
                raise ValueError("git rev-parse HEAD: fatal: cannot change to "
                                 f"'{repo}': No such file or directory")
            return "d" * 40

        patch.object(motor_integrar, "git", side_effect=git_doble).start()
        motor.avanzar(self.root)
        self.assertNotIn("linea_integrada", self.leer(A))
        self.assertNotIn("excepcion", self.leer(A))
        self.assertEqual(self.leer(B)["linea_integrada"], "c" * 40)

    def test_2_error_de_aplica_es_excepcion_unica(self):
        self.entries[A] = self.entry(A)
        self.entries[B] = self.entry(B)
        self.recibo(A)
        self.recibo(B)
        marca = Path(self.tmp.name) / "marca-aplica"
        directorio = self.reglas("aplica",
            ("primero", """
                ORDEN = 5
                def aplica(root, entry, data):
                    if data["id"].startswith("A-"):
                        raise RuntimeError("boom en aplica")
                    return False
                def avanzar(root, entry, data):
                    raise AssertionError("aplica no llamó a avanzar")
            """),
            ("segundo", SEGUNDO.format(marca=str(marca))))
        for _ in range(2):
            motor.avanzar(self.root, directorio=directorio)
        self.assertEqual(len(self.encargos()), 1)
        exc = self.leer(A)["excepcion"]
        self.assertEqual(exc["regla"], "primero")
        self.assertTrue(exc["motivo"].startswith("aplica:"))
        self.assertIn("boom en aplica", exc["motivo"])
        self.assertEqual(marca.read_text(), "xx")

    def test_3_avanzar_no_valueerror_tambien_se_aisla(self):
        self.entries[A] = self.entry(A)
        self.entries[B] = self.entry(B)
        self.recibo(A)
        self.recibo(B)
        marca = Path(self.tmp.name) / "marca-avanzar"
        contador = Path(self.tmp.name) / "veces"
        directorio = self.reglas("avanzar",
            ("primero", """
                ORDEN = 5
                def aplica(root, entry, data):
                    return data["id"].startswith("A-")
                def avanzar(root, entry, data):
                    from pathlib import Path as _Path
                    p = _Path({contador!r})
                    n = int(p.read_text() or 0) if p.exists() else 0
                    p.write_text(str(n + 1))
                    raise OSError("sin espacio")
            """.format(contador=str(contador))),
            ("segundo", SEGUNDO.format(marca=str(marca))))
        for _ in range(2):
            motor.avanzar(self.root, directorio=directorio)
        self.assertEqual(len(self.encargos()), 1)
        exc = self.leer(A)["excepcion"]
        self.assertEqual(exc["regla"], "primero")
        self.assertTrue(exc["motivo"].startswith("avanzar:"))
        self.assertIn("OSError", exc["motivo"])
        self.assertEqual(marca.read_text(), "xx")
        # EVENTOS-ESPERA-A (M-1997, decisión M-1954): con `excepcion` vigente y el
        # mismo commit el motor no reintenta la regla (punto 4b del ticket), así que
        # para ejercitar el aislamiento de `_excepcion` simula la entrega nueva que
        # se la devuelve al motor: un commit nuevo.
        self.recibo(A, commit="d" * 40)
        # Si el propio `_excepcion` falla, la pasada tampoco se corta.
        with patch.object(motor, "_excepcion", side_effect=ValueError("no escribo")):
            motor.avanzar(self.root, directorio=directorio)
        self.assertIn("falló primero",
                      Path(consumidor.ruta(self.root, "motor", "log")).read_text())

    def test_4_linea_sin_destino_no_aplica(self):
        self.entries[A] = self.entry(A, linea="CASO")
        self.recibo(A)
        self.assertIsNone(lineas.destino(self.root, "SIN-REGISTRO"))
        tumba = lambda *a, **kw: self.fail("nucleo.git se llamó sin destino")
        patch.object(motor_integrar, "git", side_effect=tumba).start()
        patch.object(nucleo, "git", side_effect=tumba).start()
        for estado, directory in (("closed", self.vivo), ("discarded", self.vivo),
                                  ("open", self.muerto), (None, self.muerto)):
            self.linea("CASO", directory, status=estado)
            self.assertFalse(motor_integrar.aplica(self.root, self.entries[A], self.leer(A)))
        self.linea("CASO", self.vivo)
        with patch.object(motor_integrar, "_espera", return_value=False):
            self.assertTrue(motor_integrar.aplica(self.root, self.entries[A], self.leer(A)))

    def test_5_integrar_sin_destino_mensaje_claro(self):
        self.entries[A] = self.entry(A, linea="MUERTA")
        self.linea("MUERTA", self.muerto, status="closed")
        datos = dict(self.entries[A], status="delivered", commit=SHA)
        inbox.write_request(str(nucleo.receipt(self.root, A)), datos)
        patch.object(lineas, "git",
                     side_effect=ValueError("git rev-parse HEAD: fatal: cannot change to "
                                            f"'{self.muerto}'")).start()
        patch.object(lineas, "_commit", return_value=SHA).start()
        with self.assertRaises(ValueError) as salida:
            self.integrate_real(self.root, A, "")
        self.assertIn("ya no tiene worktree", str(salida.exception))
        self.assertNotIn("fatal: cannot change to", str(salida.exception))

    @integracion  # el fixture clona con `cp -cR` real (protocolo-tests)
    @lento('repo git temporal del candado 6, vía worktree_fixture')
    def test_6_huerfano_en_main_lo_cierra_reconciliar(self):
        sha = worktree_fixture.init_desde_plantilla(self.project)
        self.addCleanup(worktree_fixture.cleanup, self.project)
        self.entries[A] = self.entry(A, linea="MUERTA")
        self.linea("MUERTA", self.muerto, status="closed")
        self.recibo(A, commit=sha, pr_head=sha)
        patch.object(nucleo, "_commit", side_effect=lambda project, value: value).start()
        patch.object(lineas, "_idle").start()
        patch.object(lineas, "_pr_de_linea", return_value=None).start()
        patch.object(cierre, "close", side_effect=self._cerrar).start()
        patch.object(lineas, "close_line",
                     side_effect=lambda root, nombre, sha, db: self._cerrar(root, A, sha, db)).start()
        motor.avanzar(self.root)
        self.assertEqual(self.leer(A)["status"], "closed")

    def test_7_motivo_distinto_mismo_commit_un_aviso(self):
        self.entries[A] = self.entry(A)
        self.recibo(A)
        contador = Path(self.tmp.name) / "veces-motivo"
        directorio = self.reglas("motivo", ("conflicto", """
            ORDEN = 5
            def aplica(root, entry, data):
                return True
            def avanzar(root, entry, data):
                from pathlib import Path as _Path
                p = _Path({contador!r})
                n = int(p.read_text() or 0) if p.exists() else 0
                p.write_text(str(n + 1))
                raise ValueError(("conflicto al integrar en pm/x",
                                  "merge en curso en pm/x")[n])
        """.format(contador=str(contador))))
        motor.avanzar(self.root, directorio=directorio)
        motor.avanzar(self.root, directorio=directorio)
        self.assertEqual(len(self.encargos()), 1)
        # EVENTOS-ESPERA-A (M-1997, decisión M-1954): con el pedido en manos del PM
        # y el mismo commit, el motor no reintenta la regla (punto 4b), así que la
        # `avanzar` de la segunda pasada no corre y el motivo del único [encargo]
        # queda el de la primera. Antes se reintentaba y el motivo se sobrescribía
        # con "merge en curso en pm/x" sin avisar de nuevo.
        self.assertEqual(contador.read_text(), "1")
        self.assertEqual(self.leer(A)["excepcion"]["motivo"], "conflicto al integrar en pm/x")

    def test_8_correr_registra_fallo_y_propaga(self):
        log = Path(self.tmp.name) / "motor.log"
        relanzados = []

        def trabajar():
            consumidor._numero(consumidor.ruta(self.root, "probador", "gen"), 1)
            raise ValueError("pasada rota")

        with self.assertRaisesRegex(ValueError, "pasada rota"):
            consumidor.correr("probador", self.root, trabajar,
                              relanzar=lambda: relanzados.append(1), log=str(log))
        self.assertIn("falló g=0: ValueError: pasada rota", log.read_text())
        self.assertEqual(len(relanzados), 1)

    def test_9_motor_main_sale_distinto_de_cero(self):
        with patch.object(motor, "avanzar", side_effect=ValueError("boom")):
            with self.assertRaisesRegex(ValueError, "boom"):
                motor.main([self.root])

    def test_11_ticket_terminal_no_se_integra(self):
        self.entries[A] = self.entry(A, linea="VIVA")
        self.recibo(A)
        self.linea("VIVA", self.vivo)
        self.tablero("dropped")
        # RUST-70: terminal_ticket reads the row state through the board.status
        # bridge (relay status --payload-json); patch it by name so this unit
        # test launches no real process (D-329).
        with patch.object(estado_tablero, "estado_de", return_value="dropped"):
            with patch.object(motor_integrar, "_espera", return_value=False):
                self.assertFalse(motor_integrar.aplica(self.root, self.entries[A], self.leer(A)))
        self.integra.assert_not_called()


if __name__ == "__main__":
    unittest.main()
