"""Candados del cierre automático (`scripts/cierre_auto.py`, dueño 2026-11-11).

Repos git temporales (un bare como origin) y una gestión de prueba: sin red,
sin gestión real.
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from integracion import salta_en_rapido

HERE = os.path.dirname(__file__)
sys.path.insert(0, os.path.join(HERE, ".."))
import cierre_auto  # noqa: E402
import inbox  # noqa: E402

HOY = "2026-11-11"


def fila(ticket, estado, agente="PM-nucleo"):
    return (f"| {ticket} título | LANE | — | {estado} | {agente} |"
            f" reports/{ticket}.md | 2026-11-11 |")


def tablero(*filas):
    return ("\n".join(["| Ticket | Lane | Depends on | State | Agent | Report | Updated |",
                       "|---|---|---|---|---|---|---|"] + list(filas)) + "\n")


@salta_en_rapido
class CierreTest(unittest.TestCase):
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
        self.git(self.tmp.name, "init", "--bare", "-q", "origin.git")
        self.git(self.tmp.name, "init", "-q", "-b", "main", "proj")
        self.git(self.proj, "remote", "add", "origin", self.origin)
        self.base = self.commit("base")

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

    def test_cierra_reported_en_main_y_avisa(self):
        sha = self.commit("entrega")
        self.push()
        pedido = "T-1--PM-nucleo--20261111120000-12345"
        ruta = self.gestion_ticket("epic-a", "T-1", "reported")
        antes = self.estado(ruta, "T-1")
        self.recibo(pedido, sha)
        lineas = cierre_auto.barrido(self.proj, hoy=HOY)
        self.assertEqual(len(lineas), 1)
        self.assertIn(f"cerrada T-1 ({sha[:8]} en origin/main", lineas[0])
        despues = self.estado(ruta, "T-1")
        self.assertEqual(despues[3], f"closed (auto: {sha[:8]} en origin/main {HOY})")
        self.assertEqual([c for i, c in enumerate(despues) if i != 3],
                         [c for i, c in enumerate(antes) if i != 3])
        avisos = self.avisos("PM-nucleo")
        self.assertEqual(len(avisos), 1)
        self.assertIn(f"[cierre-auto] T-1 cerrado: {sha[:8]} está en origin/main.", avisos[0])

    def test_no_cierra_si_no_esta_en_main(self):
        self.push()  # origin/main existe; la entrega queda solo en el main local
        sha = self.commit("solo local")  # sin push: solo en el main local
        ruta = self.gestion_ticket("epic-a", "T-2", "reported")
        antes = open(ruta, encoding="utf-8").read()
        self.recibo("T-2--PM-nucleo--20261111120000-12345", sha)
        self.assertEqual(cierre_auto.barrido(self.proj, hoy=HOY), [])
        self.assertEqual(open(ruta, encoding="utf-8").read(), antes)
        self.assertEqual(self.avisos("PM-nucleo"), [])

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
                self.assertEqual(cierre_auto.barrido(self.proj, hoy=HOY), [])
                with open(ruta, encoding="utf-8") as f:
                    self.assertEqual(f.read(), antes)
        self.assertEqual(self.avisos("PM-nucleo"), [])

    def test_segunda_corrida_no_repite(self):
        sha = self.commit("entrega")
        self.push()
        ruta = self.gestion_ticket("epic-a", "T-4", "reported")
        self.recibo("T-4--PM-nucleo--20261111120000-12345", sha)
        primera = cierre_auto.barrido(self.proj, hoy=HOY)
        self.assertEqual(len(primera), 1)
        texto = open(ruta, encoding="utf-8").read()
        segunda = cierre_auto.barrido(self.proj, hoy=HOY)
        self.assertEqual(segunda, [])
        self.assertEqual(open(ruta, encoding="utf-8").read(), texto)
        self.assertEqual(len(self.avisos("PM-nucleo")), 1)

    def test_duplicado_no_cierra_ninguna(self):
        sha = self.commit("entrega")
        self.push()
        r1 = self.gestion_ticket("epic-a", "T-5", "reported")
        r2 = self.gestion_ticket("epic-b", "T-5", "reported")
        antes = (open(r1, encoding="utf-8").read(), open(r2, encoding="utf-8").read())
        self.recibo("T-5--PM-nucleo--20261111120000-12345", sha)
        lineas = cierre_auto.barrido(self.proj, hoy=HOY)
        self.assertEqual(len(lineas), 1)
        self.assertIn("duplicada", lineas[0])
        self.assertIn("T-5", lineas[0])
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
        lineas = cierre_auto.barrido(self.proj, hoy=HOY)  # no levanta
        self.assertTrue(any("cerrada T-6" in l for l in lineas))
        self.assertTrue(any("no se pudo traer origin" in l for l in lineas))
        self.assertIn("closed (auto:", self.estado(ruta_ok, "T-6")[3])

    def test_en_seco_no_escribe_ni_avisa(self):
        sha = self.commit("entrega")
        self.push()
        ruta = self.gestion_ticket("epic-a", "T-8", "reported")
        antes = open(ruta, encoding="utf-8").read()
        self.recibo("T-8--PM-nucleo--20261111120000-12345", sha)
        lineas = cierre_auto.barrido(self.proj, en_seco=True, hoy=HOY)
        self.assertEqual(len(lineas), 1)
        self.assertIn("cerraría T-8", lineas[0])
        self.assertIn(sha[:8], lineas[0])
        self.assertEqual(open(ruta, encoding="utf-8").read(), antes)
        self.assertEqual(self.avisos("PM-nucleo"), [])

    def test_aviso_a_po_si_no_hay_pm(self):
        sha = self.commit("entrega")
        self.push()
        self.gestion_ticket("epic-a", "T-9", "reported", agente="—",
                            pedido="T-9--PM-fantasma--20261111120000-12345")
        self.recibo("T-9--PM-fantasma--20261111120000-12345", sha)
        lineas = cierre_auto.barrido(self.proj, hoy=HOY)
        self.assertTrue(any("cerrada T-9" in l for l in lineas))
        self.assertEqual(self.avisos("PM-nucleo"), [])
        avisos = self.avisos("PO")
        self.assertEqual(len(avisos), 1)
        self.assertIn("[cierre-auto] T-9 cerrado:", avisos[0])

    def test_superada_en_main_no_cierra(self):
        viejo = self.commit("entrega vieja")
        self.push()
        nuevo = self.commit("entrega vigente")  # sin push: la vigente no está en main
        ruta = self.gestion_ticket("epic-a", "T-10", "reported")
        antes = open(ruta, encoding="utf-8").read()
        self.recibo("T-10--PM-nucleo--20261111120000-11111", viejo)
        self.recibo("T-10--PM-nucleo--20261111130000-22222", nuevo)
        lineas = cierre_auto.barrido(self.proj, hoy=HOY)
        self.assertFalse(any("cerrada T-10" in l for l in lineas),
                         f"cerró con la superada: {lineas}")
        self.assertTrue(any("T-10" in l and "entrega superada en main" in l
                            and f"vigente {nuevo[:8]}" in l for l in lineas),
                        f"sin línea de superada: {lineas}")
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
        lineas = cierre_auto.barrido(self.proj, hoy=HOY)
        self.assertEqual(len(lineas), 1)
        self.assertIn(f"cerrada T-11 ({nuevo[:8]} en origin/main", lineas[0])
        self.assertEqual(self.estado(ruta, "T-11")[3],
                         f"closed (auto: {nuevo[:8]} en origin/main {HOY})")
        self.assertEqual(len(self.avisos("PM-nucleo")), 1)

    def test_un_solo_recibo_en_main_cierra(self):
        sha = self.commit("entrega única")
        self.push()
        ruta = self.gestion_ticket("epic-a", "T-12", "reported")
        self.recibo("T-12--PM-nucleo--20261111120000-12345", sha)
        lineas = cierre_auto.barrido(self.proj, hoy=HOY)
        self.assertEqual(len(lineas), 1)
        self.assertIn(f"cerrada T-12 ({sha[:8]} en origin/main", lineas[0])
        self.assertEqual(self.estado(ruta, "T-12")[3],
                         f"closed (auto: {sha[:8]} en origin/main {HOY})")


if __name__ == "__main__":
    unittest.main()
