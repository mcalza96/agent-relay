"""FOCO-CADUCA: candados unitarios del vencimiento declarado por fila.

Ningún test escribe la gestión real ni lanza procesos: cada caso arma un foco
temporal y inyecta los estados de STATUS/PR. Los candados duros son (1) la cita
de toda fila movida queda byte a byte idéntica y una segunda corrida no escribe;
(2) fail-closed sin STATUS o sin PR; (3) un aviso por par de Scope repetido;
(4) la tabla sin Caduca se lee igual; (5) la migración es única y con respaldo.
"""
import datetime
import hashlib
import os
import tempfile
import unittest
from unittest import mock

import tests  # noqa: F401, E402 -- aísla la gestión de la máquina en los tests
import focus  # noqa: E402
from board import focus_mantener  # noqa: E402
from sweep import sweep as barrido  # noqa: E402

TABLA = "| Id | Kind | Scope | Human's words | Date | Supersedes | Status | Caduca |"
SEP = "|---|---|---|---|---|---|---|---|"
TABLA_VIEJA = "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |"
SEP_VIEJA = "|---|---|---|---|---|---|---|"
HOY = datetime.date(2026, 11, 30)


def fila(ident, palabras, estado, caduca="—", scope="project", kind="decision",
         fecha="2026-11-20"):
    return f"| {ident} | {kind} | {scope} | {palabras} | {fecha} | — | {estado} | {caduca} |"


def palabras(texto):
    """Celdas «Human's words» de toda fila D, sin tocarlas."""
    return [c[3] for c in (l.strip().strip("|").split("|") for l in texto.splitlines()
                           if l.startswith("| D-")) if len(c) > 3]


def huella(texto):
    return hashlib.sha256("\n".join(sorted(palabras(texto))).encode("utf-8")).hexdigest()


class FocoCaducaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = tmp.name
        self.gestion = os.path.join(self.base, "gestion")
        self.foco = os.path.join(self.gestion, "focus")
        self.buzon = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.foco, "lines"))
        os.makedirs(os.path.join(self.gestion, "epic-x"))
        os.makedirs(self.buzon)
        self.proyecto = os.path.join(self.foco, "PROJECT.md")
        self.escribir(self.proyecto, self.documento([
            fila("D-1", "«objetivo»", "in force", kind="objective")]))

    def escribir(self, ruta, texto):
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(texto)

    def leer(self, ruta):
        with open(ruta, "rb") as f:
            return f.read()

    def documento(self, filas, archived="", con_caduca=True):
        tabla, sep = (TABLA, SEP) if con_caduca else (TABLA_VIEJA, SEP_VIEJA)
        return ("# Focus\n\n**Level:** project\n**State:** active\n\n"
                + tabla + "\n" + sep + "\n" + "\n".join(filas) + "\n\n"
                + "## Archived\n\n" + tabla + "\n" + sep + "\n" + archived + "\n")

    def status(self, celdas):
        self.escribir(os.path.join(self.gestion, "epic-x", "STATUS.md"),
                      "# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                      "|---|---|---|---|---|---|---|\n" + "\n".join(celdas) + "\n")

    def test_ticket_closed_archiva_con_cita_byte_a_byte(self):
        self.status(["| TEST-1 | pm/tests | - | closed | - | - | 2026-11-30 |",
                     "| TEST-2 | pm/tests | - | in progress | - | - | 2026-11-30 |"])
        self.escribir(self.proyecto, self.documento([
            fila("D-1", "«objetivo»", "in force", kind="objective"),
            fila("D-2", "«autoriza 28→29: no tocar esta cita π»", "in force",
                 caduca="ticket:TEST-1"),
            fila("D-3", "«sigue rigiendo»", "in force", caduca="ticket:TEST-2")]))
        antes = huella(self.leer(self.proyecto).decode("utf-8"))
        estados = {"TEST-1": "closed", "TEST-2": "in progress"}
        cambios = focus.archivar(self.foco, hoy=HOY, estados_ticket=estados, prs={})
        self.assertTrue(any("Archived" in c for c in cambios), cambios)
        texto = self.leer(self.proyecto).decode("utf-8")
        top, arch = texto.split("## Archived", 1)
        self.assertNotIn("D-2 |", top)
        self.assertIn("D-3 |", top)
        self.assertIn("expired (ticket:TEST-1, 2026-11-30)", arch)
        self.assertIn("«autoriza 28→29: no tocar esta cita π»", arch)
        self.assertEqual(huella(texto), antes)  # byte a byte, sin reescribir la cita
        contenido = self.leer(self.proyecto)
        self.assertEqual(focus.archivar(self.foco, hoy=HOY, estados_ticket=estados, prs={}), [])
        self.assertEqual(self.leer(self.proyecto), contenido)  # segunda corrida, idempotente

    def test_fecha_de_ayer_archiva_y_la_de_hoy_no(self):
        self.escribir(self.proyecto, self.documento([
            fila("D-1", "«objetivo»", "in force", kind="objective"),
            fila("D-2", "«aprobación de ayer»", "in force", caduca="fecha:2026-11-29"),
            fila("D-3", "«aprobación de hoy»", "in force", caduca="fecha:2026-11-30")]))
        antes = huella(self.leer(self.proyecto).decode("utf-8"))
        focus.archivar(self.foco, hoy=HOY, estados_ticket={}, prs={})
        texto = self.leer(self.proyecto).decode("utf-8")
        top, arch = texto.split("## Archived", 1)
        self.assertIn("expired (fecha:2026-11-29, 2026-11-30)", arch)
        self.assertIn("«aprobación de hoy»", top)
        self.assertEqual(huella(texto), antes)

    def test_pr_mergeado_archiva_y_pr_abierto_no(self):
        self.escribir(self.proyecto, self.documento([
            fila("D-1", "«objetivo»", "in force", kind="objective"),
            fila("D-2", "«gate cerrado»", "in force", caduca="pr:7"),
            fila("D-3", "«gate abierto»", "in force", caduca="pr:8")]))
        focus.archivar(self.foco, hoy=HOY, estados_ticket={},
                       prs={"7": "merged", "8": "open"})
        texto = self.leer(self.proyecto).decode("utf-8")
        top, arch = texto.split("## Archived", 1)
        self.assertIn("expired (pr:7, 2026-11-30)", arch)
        self.assertIn("«gate abierto»", top)

    def test_sin_status_ni_pr_legible_no_mueve_nada(self):
        self.escribir(self.proyecto, self.documento([
            fila("D-1", "«objetivo»", "in force", kind="objective"),
            fila("D-2", "«sin STATUS»", "in force", caduca="ticket:TEST-1"),
            fila("D-3", "«sin PR»", "in force", caduca="pr:9")]))
        antes = self.leer(self.proyecto)
        self.assertEqual(focus.archivar(self.foco, hoy=HOY,
                                        estados_ticket={}, prs={}), [])
        self.assertEqual(self.leer(self.proyecto), antes)
        self.assertIn("«sin STATUS»", self.leer(self.proyecto).decode("utf-8"))

    def test_mismo_scope_normado_aviso_una_sola_vez(self):
        self.escribir(self.proyecto, self.documento([
            fila("D-1", "«objetivo»", "in force", kind="objective"),
            fila("D-2", "«gate con concurrencia 3»", "in force", scope="Concurrencia",
                 fecha="2026-11-18"),
            fila("D-3", "«gate con N=4 fijo»", "in force", scope="CONCURRENCIA",
                 fecha="2026-11-21")]))
        texto = self.leer(self.proyecto).decode("utf-8")
        avisos = focus.check(texto, 60)
        pares = [a for a in avisos if "rigen el mismo alcance" in a]
        self.assertEqual(len(pares), 1, avisos)
        self.assertIn("D-2 y D-3", pares[0])
        self.assertIn("¿D-3 reemplaza a D-2?", pares[0])
        self.assertEqual(self.leer(self.proyecto).decode("utf-8"), texto)  # no reemplaza nada

        enviados = []

        def enviar(root, clase, remitente, mensaje):
            enviados.append(mensaje)

        opciones = dict(enviar=enviar, archivar=lambda foco: [], checar=lambda foco: pares)
        barrido.foco_coherente(self.gestion, self.buzon, **opciones)
        barrido.foco_coherente(self.gestion, self.buzon, **opciones)
        self.assertEqual(len(enviados), 1, enviados)  # huella dedup, una vez por par

    def test_tabla_sin_columna_caduca_se_lee_igual(self):
        self.escribir(self.proyecto, self.documento([
            "| D-1 | objective | project | «objetivo» | 2026-11-20 | — | in force |",
            "| D-2 | decision | project | «ejecutada» | 2026-11-20 | — | executed (X-1) |"],
            con_caduca=False))
        parsed = focus.directives(self.leer(self.proyecto).decode("utf-8").splitlines())
        self.assertEqual([d.caduca for d in parsed], ["—", "—"])
        flags = focus.check(self.leer(self.proyecto).decode("utf-8"), 60)
        self.assertEqual([f for f in flags if "Caduca" in f or "caduca" in f], [])
        antes = self.leer(self.proyecto).decode("utf-8")
        focus.archivar(self.foco, hoy=HOY, estados_ticket={}, prs={})
        _, arch = self.leer(self.proyecto).decode("utf-8").split("## Archived", 1)
        self.assertIn("| D-2 | decision | project | «ejecutada» | 2026-11-20 | — | executed (X-1) |",
                      arch)
        self.assertNotIn("expired", self.leer(self.proyecto).decode("utf-8"))
        self.assertEqual(huella(antes), huella(self.leer(self.proyecto).decode("utf-8")))

    @unittest.skipUnless(hasattr(focus, "add"), "requiere FOCO-CADUCA: focus.add nuevo")
    def test_add_deduce_caduca_sin_editar_la_cita(self):
        ruta = os.path.join(self.foco, "lines", "nueva.md")
        self.escribir(ruta, self.documento([
            fila("D-1", "«objetivo»", "in force", kind="objective")]))
        cita = "«no me cambies ni una tilde: gestión»"
        devuelta = focus.add(ruta, "D-2", "decision", "T-07", cita, hoy=HOY)
        self.assertIn("| ticket:T-07 |", devuelta)
        self.assertEqual(focus.caduca_para("project", "«noche 28→29»", HOY), "fecha:2026-11-29")
        contenido = self.leer(ruta).decode("utf-8")
        self.assertIn(cita, contenido)
        self.assertIn("| D-1 | objective | project | «objetivo» | 2026-11-20 | — | in force | — |",
                      contenido)
        self.assertIn(focus.caduca_para("project", "«mañana lo vemos»", HOY), "fecha:2026-12-01")
        self.assertEqual(focus.caduca_para("project", "«mañana lo vemos»", HOY), "fecha:2026-12-01")
        self.assertEqual(focus.caduca_para("project", "«prosa durable»", HOY), "—")

    def test_aviso_semanal_no_archiva_nada(self):
        self.escribir(self.proyecto, self.documento([
            fila("D-1", "«objetivo»", "in force", kind="objective", fecha="2026-11-20"),
            fila("D-6", "«legado olvidado»", "in force", scope="LEGACY-1",
                 fecha="2026-11-01")]))
        antes = self.leer(self.proyecto)
        with mock.patch.object(focus_mantener, "estados_tablero",
                               return_value={"OTHER": "in progress"}):
            avisos = focus.durables_inactivas(self.foco, HOY)
            self.assertEqual(len(avisos), 1, avisos)
            self.assertIn("LEGACY-1", avisos[0])
            self.assertIn("¿sigue vigente?", avisos[0])
            enviados = []
            barrido.foco_coherente(
                self.gestion, self.buzon, enviar=lambda r, c, re, t: enviados.append(t),
                archivar=lambda foco: [], checar=lambda foco: [])
        self.assertTrue(any("aviso semanal" in m for m in enviados), enviados)
        self.assertEqual(self.leer(self.proyecto), antes)  # no archiva nada

    def test_migracion_no_escribe_guiones_en_la_cita_ni_en_el_separador(self):
        # Regresión medida en lines/mejora-ciclo-f1.md: el separador va DESPUÉS
        # de una fila bajo ## Archived; no se puede asumir que es la línea +1.
        texto = ("# Focus\n\n**Level:** project\n**State:** active\n\n"
                 + TABLA_VIEJA + "\n" + SEP_VIEJA + "\n"
                 + "| D-1 | objective | project | «objetivo» | 2026-11-20 | — | in force |\n\n"
                 + "## Archived\n\n" + TABLA_VIEJA + "\n"
                 + "| D-41 | decision | project | «ejecutada» | 2026-11-20 | D-1 | executed (X) |\n"
                 + SEP_VIEJA + "\n")
        self.escribir(self.proyecto, texto)
        focus.migrar_caduca(self.foco, hoy=HOY, respaldo=os.path.join(self.base, "respaldo"))
        salida = self.leer(self.proyecto).decode("utf-8")
        self.assertIn("«ejecutada» | 2026-11-20 | D-1 | executed (X) | — |", salida)
        self.assertEqual(salida.count(SEP), 2)
        self.assertEqual(salida.count("«ejecutada»"), 1)

    def test_migracion_unica_con_respaldo(self):
        self.escribir(self.proyecto, self.documento([
            "| D-1 | objective | project | «objetivo» | 2026-11-20 | — | in force |",
            "| D-2 | decision | T-07 | «autorización del ticket» | 2026-11-20 | — | in force |",
            "| D-3 | decision | project | «durable» | 2026-11-20 | — | in force |"],
            con_caduca=False))
        antes = self.leer(self.proyecto)
        respaldo = os.path.join(self.base, "respaldo")
        cambios = focus.migrar_caduca(self.foco, hoy=HOY, respaldo=respaldo)
        self.assertEqual(len(cambios), 1, cambios)
        self.assertEqual(self.leer(os.path.join(respaldo, "PROJECT.md")), antes)
        texto = self.leer(self.proyecto).decode("utf-8")
        self.assertIn("| ticket:T-07 |", texto)
        self.assertIn("| — |", texto)
        self.assertEqual(huella(texto), huella(antes.decode("utf-8")))  # citas intactas
        self.assertEqual(focus.migrar_caduca(self.foco, hoy=HOY, respaldo=respaldo), [])


if __name__ == "__main__":
    unittest.main()
