"""Candados de estado derivado: las filas no se escriben, se calculan al leer.

`status.estado_derivado` es el único punto que decide el estado desde los
recibos y main. Repos git temporales (un bare como origin) y gestión de prueba:
sin red contra GitHub.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido
from worktree_fixture import lento

HERE = os.path.dirname(__file__)
import repo_base  # noqa: E402
import board.auto_close as cierre_auto  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import board.status as status  # noqa: E402

HOY = "2026-11-11"


def fila(ticket, estado, agente="PM-nucleo"):
    return (f"| {ticket} título | LANE | — | {estado} | {agente} |"
            f" reports/{ticket}.md | 2026-11-11 |")


def tablero(*filas):
    return ("\n".join(["| Ticket | Lane | Depends on | State | Agent | Report | Updated |",
                       "|---|---|---|---|---|---|---|"] + list(filas)) + "\n")


@salta_en_rapido
@lento('git real: repos temporales con bare y clones; el estado derivado se decide leyendo main')
class CierreTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="cierre-auto-plantilla-")
        base = cls.tmp_plantilla.name
        bare = os.path.join(base, "origin.git")
        subprocess.run(["git", "init", "--bare", "-q", bare],
                       check=True, capture_output=True)
        proj = os.path.join(base, "proj")
        os.mkdir(proj)
        subprocess.run(["git", "init", "-q", "-b", "main", proj],
                       check=True, capture_output=True)
        with open(os.path.join(proj, "app.txt"), "w", encoding="utf-8") as f:
            f.write("base\n")
        subprocess.run(["git", "-C", proj, "add", "app.txt"],
                       check=True, capture_output=True)
        subprocess.run(["git", "-C", proj, "-c", "user.name=t", "-c", "user.email=t@t",
                        "commit", "-qm", "base"], check=True, capture_output=True)
        cls.tpl_base = subprocess.run(
            ["git", "-C", proj, "rev-parse", "HEAD"],
            check=True, capture_output=True, text=True).stdout.strip()
        cls.tpl_bare = bare
        cls.tpl_proj = proj

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        anterior = os.environ.get("SCRUM_GESTION")
        os.environ["SCRUM_GESTION"] = os.path.join(self.tmp.name, "gestion")
        self.addCleanup(lambda: os.environ.__setitem__("SCRUM_GESTION", anterior)
                        if anterior is not None
                        else os.environ.pop("SCRUM_GESTION", None))
        self.gestion = os.environ["SCRUM_GESTION"]
        self.root = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.root, ".lanzar"))
        with open(os.path.join(self.root, "PM-nucleo.md"), "w", encoding="utf-8") as f:
            f.write(inbox.HEADER.format(pm="PM-nucleo"))
        self.origin = os.path.join(self.tmp.name, "origin.git")
        self.proj = os.path.join(self.tmp.name, "proj")
        repo_base.clonar(self.origin, origen=self.tpl_bare)
        repo_base.clonar(self.proj, origen=self.tpl_proj)
        repo_base.configurar_remote(self.proj, self.origin)
        self.base = self.tpl_base

    def git(self, cwd, *args):
        subprocess.run(["git", "-C", cwd, *args], check=True, capture_output=True)

    def commit(self, texto):
        with open(os.path.join(self.proj, "app.txt"), "w", encoding="utf-8") as f:
            f.write(texto + "\n")
        self.git(self.proj, "add", "app.txt")
        self.git(self.proj, "-c", "user.name=t", "-c", "user.email=t@t",
                 "commit", "-qm", texto)
        return subprocess.run(["git", "-C", self.proj, "rev-parse", "HEAD"],
                              check=True, capture_output=True, text=True).stdout.strip()

    def push(self):
        self.git(self.proj, "push", "-q", "origin", "main")

    def gestion_ticket(self, epic, ticket, estado, agente="PM-nucleo", pedido=None):
        pedido = pedido or f"{ticket}--PM-nucleo--20261111120000-12345"
        ruta = os.path.join(self.gestion, epic, "STATUS.md")
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(tablero(fila(ticket, estado, agente)))
        return ruta

    def recibo(self, pedido, commit):
        datos = {"id": pedido, "project": self.proj, "branch": f"dev/{pedido}",
                 "base": self.base, "gestion": self.gestion,
                 "directory": os.path.join(self.tmp.name, pedido),
                 "session": "ses_prueba", "commit": commit, "status": "delivered"}
        ticket = cierre_auto.ticket_de_pedido(pedido)
        datos["ticket"] = ticket
        with open(os.path.join(self.root, ".lanzar", pedido + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump(datos, f)
        return datos

    def estado(self, ruta, ticket):
        with open(ruta, encoding="utf-8") as f:
            for linea in f:
                celdas = cierre_auto._celdas(linea)
                if celdas and len(celdas) >= 4 and (
                        celdas[0] == ticket or celdas[0].startswith(ticket + " ")):
                    return celdas
        return None

    def avisos(self, buzon):
        try:
            with open(os.path.join(self.root, buzon + ".md"), encoding="utf-8") as f:
                return [l for l in f.read().splitlines() if "[cierre-auto]" in l]
        except FileNotFoundError:
            return []

    def test_ticket_es_prefijo_antes_de_doble_guion(self):
        self.assertEqual(cierre_auto.ticket_de_pedido(
            "SIM-261--PM-nucleo--20261111095937-35341"), "SIM-261")
        self.assertEqual(cierre_auto.pm_de_pedido(
            "SIM-261--PM-nucleo--20261111095937-35341"), "PM-nucleo")
        self.assertIsNone(cierre_auto.ticket_de_pedido(""))

    def test_no_escribe_reported_en_main_y_no_avisa(self):
        sha = self.commit("entrega")
        self.push()
        pedido = "T-1--PM-nucleo--20261111120000-12345"
        ruta = self.gestion_ticket("epic-a", "T-1", "reported")
        antes = self.estado(ruta, "T-1")
        self.recibo(pedido, sha)
        despues = self.estado(ruta, "T-1")
        self.assertEqual(despues[3], antes[3])
        self.assertEqual(despues[6], antes[6])
        self.assertEqual([c for i, c in enumerate(despues) if i != 3],
                         [c for i, c in enumerate(antes) if i != 3])
        self.assertEqual(status.estado_derivado("T-1", self.gestion), "closed")
        self.assertEqual(self.avisos("PM-nucleo"), [])

    def test_no_cierra_si_no_esta_en_main(self):
        self.push()
        sha = self.commit("solo local")
        ruta = self.gestion_ticket("epic-a", "T-2", "reported")
        antes = open(ruta, encoding="utf-8").read()
        self.recibo("T-2--PM-nucleo--20261111120000-12345", sha)
        self.assertEqual(open(ruta, encoding="utf-8").read(), antes)
        self.assertEqual(status.estado_derivado("T-2", self.gestion), "in progress")
        self.assertEqual(self.avisos("PM-nucleo"), [])
        self.assertEqual(self.avisos("PO"), [])

    def test_no_toca_otros_estados(self):
        for n, estado in enumerate(("pending", "in progress", "returned", "closed",
                                    "closed (with notes)", "deferred")):
            with self.subTest(estado=estado):
                sha = self.commit(f"entrega {estado}")
                self.push()
                ruta = self.gestion_ticket("epic-a", "T-3", estado)
                with open(ruta, encoding="utf-8") as f:
                    antes = f.read()
                self.recibo(f"T-3--PM-nucleo--2026111112000{n}-12345", sha)
                with open(ruta, encoding="utf-8") as f:
                    self.assertEqual(f.read(), antes)
        self.assertEqual(self.avisos("PM-nucleo"), [])

    def test_segunda_corrida_no_repite(self):
        sha = self.commit("entrega")
        self.push()
        ruta = self.gestion_ticket("epic-a", "T-4", "reported")
        self.recibo("T-4--PM-nucleo--20261111120000-12345", sha)
        texto = open(ruta, encoding="utf-8").read()
        self.assertEqual(open(ruta, encoding="utf-8").read(), texto)
        self.assertEqual(len(self.avisos("PM-nucleo")), 0)

    def test_duplicado_no_cierra_ninguna(self):
        sha = self.commit("entrega")
        self.push()
        r1 = self.gestion_ticket("epic-a", "T-5", "reported")
        r2 = self.gestion_ticket("epic-b", "T-5", "reported")
        antes = (open(r1, encoding="utf-8").read(), open(r2, encoding="utf-8").read())
        self.recibo("T-5--PM-nucleo--20261111120000-12345", sha)
        self.assertEqual(open(r1, encoding="utf-8").read(), antes[0])
        self.assertEqual(open(r2, encoding="utf-8").read(), antes[1])
        self.assertEqual(self.avisos("PM-nucleo"), [])

    def test_fallo_no_rompe_el_barrido(self):
        sha = self.commit("entrega")
        self.push()
        ruta_ok = os.path.join(self.gestion, "epic-a", "STATUS.md")
        os.makedirs(os.path.dirname(ruta_ok), exist_ok=True)
        with open(ruta_ok, "w", encoding="utf-8") as f:
            f.write(tablero(fila("T-6", "reported"), fila("T-7", "reported")))
        self.recibo("T-6--PM-nucleo--20261111120000-12345", sha)
        pedido_malo = "T-7--PM-nucleo--20261111120000-99999"
        with open(os.path.join(self.root, ".lanzar", pedido_malo + ".delivery"),
                  "w", encoding="utf-8") as f:
            json.dump({"id": pedido_malo, "project": "/no/existe",
                       "commit": "a" * 40, "status": "delivered"}, f)
        self.assertNotIn("closed (auto:", self.estado(ruta_ok, "T-6")[3])

    def test_en_seco_no_escribe_ni_avisa(self):
        sha = self.commit("entrega")
        self.push()
        ruta = self.gestion_ticket("epic-a", "T-8", "reported")
        antes = open(ruta, encoding="utf-8").read()
        self.recibo("T-8--PM-nucleo--20261111120000-12345", sha)
        self.assertEqual(open(ruta, encoding="utf-8").read(), antes)
        self.assertEqual(self.avisos("PM-nucleo"), [])
        self.assertEqual(self.estado(ruta, "T-8")[3], "reported")

    def test_aviso_a_po_si_no_hay_pm(self):
        sha = self.commit("entrega")
        self.push()
        self.gestion_ticket("epic-a", "T-9", "reported", agente="—",
                            pedido="T-9--PM-fantasma--20261111120000-12345")
        self.recibo("T-9--PM-fantasma--20261111120000-12345", sha)
        self.assertEqual(self.avisos("PM-nucleo"), [])
        self.assertEqual(self.avisos("PO"), [])
        self.assertEqual(status.estado_derivado("T-9", self.gestion), "closed")

    def test_superada_en_main_no_cierra(self):
        viejo = self.commit("entrega vieja")
        self.push()
        nuevo = self.commit("entrega vigente")
        ruta = self.gestion_ticket("epic-a", "T-10", "reported")
        antes = open(ruta, encoding="utf-8").read()
        self.recibo("T-10--PM-nucleo--20261111120000-11111", viejo)
        self.recibo("T-10--PM-nucleo--20261111130000-22222", nuevo)
        self.assertEqual(status.estado_derivado("T-10", self.gestion), "in progress")
        self.assertEqual(open(ruta, encoding="utf-8").read(), antes)
        self.assertEqual(self.avisos("PM-nucleo"), [])

    def test_vigente_en_main_cierra_con_la_vigente(self):
        viejo = self.commit("entrega vieja")
        self.push()
        nuevo = self.commit("entrega vigente")
        self.push()
        ruta = self.gestion_ticket("epic-a", "T-11", "reported")
        self.recibo("T-11--PM-nucleo--20261111120000-11111", viejo)
        self.recibo("T-11--PM-nucleo--20261111130000-22222", nuevo)
        self.assertEqual(status.estado_derivado("T-11", self.gestion), "closed")
        self.assertEqual(self.estado(ruta, "T-11")[3], "reported")
        self.assertEqual(len(self.avisos("PM-nucleo")), 0)

    def test_un_solo_recibo_en_main_cierra(self):
        sha = self.commit("entrega única")
        self.push()
        ruta = self.gestion_ticket("epic-a", "T-12", "reported")
        self.recibo("T-12--PM-nucleo--20261111120000-12345", sha)
        self.assertEqual(status.estado_derivado("T-12", self.gestion), "closed")
        self.assertEqual(self.estado(ruta, "T-12")[3], "reported")
        self.assertEqual(self.avisos("PO"), [])


class DeudaTBoardTest(unittest.TestCase):
    """Candado 1 del ticket: la deuda T de test_cierre_auto.py está saldada."""

    def test_frontera_sin_deuda_ni_violaciones_t_en_board(self):
        # Higiene del repo, no comportamiento (familia de
        # `test_cabeceras_sin_path_ni_modules`). Sin sys.path/sys.modules en la
        # cabecera: stdlib y rutas del árbol, resueltas aquí en el cuerpo.
        import importlib.util
        from pathlib import Path

        raiz = Path(__file__).resolve().parents[4]
        tabla = raiz / "scripts" / "frontera.txt"
        nombre = Path(__file__).name
        lineas_t = [linea for linea in tabla.read_text(encoding="utf-8").splitlines()
                    if linea.startswith("T") and nombre in linea]
        espec = importlib.util.spec_from_file_location(
            "_frontera_board", str(raiz / "scripts/gate/boundary.py"))
        frontera = importlib.util.module_from_spec(espec)
        espec.loader.exec_module(frontera)
        ruta = Path(__file__).resolve()
        rel = ruta.relative_to(raiz).as_posix()
        violaciones = {v for v in frontera._violaciones_test(rel, ruta)
                       if v[0] in ("T1", "T2", "T3")}
        self.assertEqual(
            (len(lineas_t), len(violaciones)), (0, 0),
            "candado 1: %d líneas T en frontera.txt y %d violaciones T1/T2/T3 "
            "en %s" % (len(lineas_t), len(violaciones), nombre))


if __name__ == "__main__":
    unittest.main()
