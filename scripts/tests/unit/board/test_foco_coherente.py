"""FOCO-COHERENTE: candados de la nueva coherencia del ancla, sobre COPIAS.

Ningún test escribe la gestión real: cada caso arma un foco temporal. Los
candados duros son (1) las palabras de cada fila movida quedan byte a byte
idénticas y una segunda corrida no cambia nada; (2) decisiones sin fila;
(3) mapa de líneas solo en el ancla del PO; (4) reanclaje por diferencia;
(5) aviso al PO dedup por huella; (6) focus.py y sweep.py no crecen >30 líneas sobre main.
"""
import collections
import datetime
import json
import os
import subprocess
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SCRIPTS = os.path.abspath(os.path.join(HERE, ".."))
REPO = os.path.abspath(os.path.join(SCRIPTS, ".."))

import tests  # noqa: F401, E402 -- aísla la gestión de la máquina en los tests
from integracion import integracion  # noqa: E402 -- el candado de tamaño lee git
from worktree_fixture import lento  # noqa: E402 -- el gate lo declara como integración
import wakeup.wake as despertar  # noqa: E402
import board.focus as focus  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.roles as roles  # noqa: E402
from sweep import sweep as barrido  # noqa: E402 -- el paquete sweep no reexporta

TABLA = "| Id | Kind | Scope | Human's words | Date | Supersedes | Status |"
SEP = "|---|---|---|---|---|---|---|"


def fila(ident, palabras, estado, fecha="2026-11-20", sup="—", kind="decision"):
    return f"| {ident} | {kind} | project | {palabras} | {fecha} | {sup} | {estado} |"


class FocoCoherenteTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = tmp.name
        self.gestion = os.path.join(self.base, "gestion")
        self.foco = os.path.join(self.gestion, "focus")
        self.buzon = os.path.join(self.gestion, "inbox")
        os.makedirs(os.path.join(self.foco, "lines"))
        os.makedirs(self.buzon)
        self.proyecto = os.path.join(self.foco, "PROJECT.md")

    def escribir(self, ruta, texto):
        with open(ruta, "w", encoding="utf-8") as f:
            f.write(texto)

    def leer(self, ruta):
        with open(ruta, "rb") as f:
            return f.read()

    def proyecto_con(self, filas, archived=""):
        texto = ("# Focus\n\n**Level:** project\n**State:** active\n\n"
                 + TABLA + "\n" + SEP + "\n" + "\n".join(filas) + "\n\n"
                 + "## Archived\n\n" + TABLA + "\n" + SEP + "\n" + archived + "\n")
        self.escribir(self.proyecto, texto)
        return texto

    def palabras_de(self, texto):
        """Las palabras humanas de cada fila D, en orden, sin tocarlas."""
        return [fila.split("|")[4].strip() for fila in texto.splitlines()
                if fila.startswith("| D-") and len(fila.split("|")) >= 7]

    def test_archivar_mueve_palabras_byte_a_byte_y_es_idempotente(self):
        movidas = [
            fila("D-2", "«reemplazada por D-1»", "superseded by D-1", sup=""),
            fila("D-3", "«ya ejecutada»", "executed (D-3-report)"),
            fila("D-4", "«vieja repetida»", "in force", fecha="2026-11-01"),
            fila("D-4", "«copia más nueva»", "in force", fecha="2026-11-02"),
        ]
        original = self.proyecto_con(
            [fila("D-1", "«objetivo»", "in force", kind="objective")] + movidas)
        antes = self.palabras_de(original)
        cambios = focus.archivar(self.foco)
        self.assertTrue(any("Archived" in c for c in cambios), cambios)
        self.assertTrue(any("renumerados" in c for c in cambios), cambios)
        despues = self.leer(self.proyecto).decode("utf-8")
        top, arch = despues.split("## Archived", 1)
        self.assertNotIn("superseded by D-1", top)
        self.assertNotIn("executed (D-3-report)", top)
        self.assertEqual(len(top.split("| D-4 |")) - 1, 1)  # queda el más antiguo
        self.assertEqual(collections.Counter(self.palabras_de(despues)),
                         collections.Counter(antes))  # byte a byte, sin reescribir
        for fila_movida in movidas[:2]:  # las que no están in force
            self.assertIn(fila_movida, arch)  # la fila entera, sin tocar una palabra
        # Las dos copias del id repetido siguen en el ancla: solo cambia el Id.
        self.assertEqual(len(top.split("| D-4 |")) - 1, 1)
        self.assertEqual(len(top.split("| D-5 |")) - 1, 1)
        renombrada = next(l for l in top.splitlines() if "«copia más nueva»" in l)
        self.assertEqual(renombrada.split("|")[4:], movidas[3].split("|")[4:])
        flags = [f for f in focus.check(despues, 60)
                 if any(palabra in f for palabra in ("repeats", "is executed",
                                                     "is superseded", "supersedes"))]
        self.assertEqual(flags, [], flags)
        contenido = self.leer(self.proyecto)
        self.assertEqual(focus.archivar(self.foco), [])  # segunda corrida
        self.assertEqual(self.leer(self.proyecto), contenido)

    def test_linea_cerrada_se_mueve_a_archivadas_sin_editar(self):
        self.proyecto_con([fila("D-1", "«objetivo»", "in force", kind="objective")])
        linea = os.path.join(self.foco, "lines", "vieja.md")
        texto = ("# Línea vieja\n\n**Level:** line\n**State:** closed (2026-11-01)\n\n"
                 + TABLA + "\n" + SEP + "\n" + fila("D-9", "«texto intacto»", "in force") + "\n")
        self.escribir(linea, texto)
        focus.archivar(self.foco)
        destino = os.path.join(self.foco, "lines", "archivadas", "vieja.md")
        self.assertFalse(os.path.exists(linea))
        self.assertEqual(self.leer(destino), texto.encode("utf-8"))
        self.assertEqual(focus.archivar(self.foco), [])

    def test_decision_dueño_sin_fila_y_con_cita(self):
        self.proyecto_con([
            fila("D-1", "«objetivo»", "in force", fecha="2026-11-25", kind="objective")])
        mid = inbox.send(self.buzon, "PO", "PM-x", "[decisión-dueño] M-77: «cambia el ancla»",
                         when="2026-11-26 10:00 +0000")
        hoy = datetime.date(2026, 11, 30)
        flags = [f for f in focus.check_dir(self.foco, 60, today=hoy) if mid in f]
        self.assertTrue(flags, "la decisión del 26 sin fila debe marcarse")
        self.assertIn("[decisión-dueño]", flags[0])
        self.proyecto_con([
            fila("D-1", "«objetivo»", "in force", fecha="2026-11-25", kind="objective"),
            fila("D-2", f"«verbatim {mid} citado»", "in force", fecha="2026-11-25", sup="D-1")])
        sin = [f for f in focus.check_dir(self.foco, 60, today=hoy) if mid in f]
        self.assertEqual(sin, [], sin)

    def test_decision_sin_citar_exige_etiqueta_al_inicio_y_id_del_mensaje(self):
        self.proyecto_con([
            fila("D-1", "«objetivo»", "in force", fecha="2026-11-25", kind="objective")])
        hoy = datetime.date(2026, 11, 30)
        # Rechazo del lanzador (M-6066/M-6068): cita la etiqueta a mitad del texto.
        inbox.send(self.buzon, "PM-x", "PO",
                   "[aviso] M-600 rechazo del lanzador: cita [decisión-dueño] M-601 en el texto",
                   when="2026-11-28 10:00 +0000")
        # Decisión real al inicio: el id del mensaje no es el M-NNN que cita el texto.
        mid = inbox.send(self.buzon, "PO", "PM-x", "[decisión-dueño] M-602: «cambia el ancla»",
                         when="2026-11-29 10:00 +0000")
        flags = [f for f in focus.check_dir(self.foco, 60, today=hoy)
                 if "sin fila que lo cite" in f]
        self.assertFalse(any("M-600" in f or "M-601" in f for f in flags), flags)
        self.assertTrue(flags, flags)
        self.assertTrue(all("[decisión-dueño]" in f for f in flags), flags)
        self.assertTrue(any(mid in f for f in flags), flags)  # msg.id, no el M-NNN del texto
        self.assertFalse(any("M-602" in f for f in flags), flags)

    def test_decision_vigente_sin_cita_se_marca(self):
        self.proyecto_con([fila("D-1", "«objetivo»", "in force", fecha="2026-11-25",
                                kind="objective")])
        dd = os.path.join(self.gestion, "decisiones")
        os.makedirs(dd)
        self.escribir(os.path.join(dd, "cambio-2026-11-29.md"),
                      "estado: vigente\nfecha: 2026-11-29\n\ndecide M-88\n")
        hoy = datetime.date(2026, 11, 30)
        flags = [f for f in focus.check_dir(self.foco, 60, today=hoy)
                 if "cambio-2026-11-29" in f]
        self.assertEqual(len(flags), 1, flags)
        self.proyecto_con([
            fila("D-1", "«objetivo»", "in force", fecha="2026-11-25", kind="objective"),
            fila("D-2", "«cita cambio-2026-11-29»", "in force", fecha="2026-11-25")])
        self.assertEqual([f for f in focus.check_dir(self.foco, 60, today=hoy)
                          if "cambio-2026-11-29" in f], [])

    def test_mapa_de_lineas_solo_en_el_ancla_del_po(self):
        self.proyecto_con([fila("D-1", "«objetivo»", "in force", kind="objective")])
        self.escribir(os.path.join(self.foco, "lines", "tests.md"),
                      "# Línea tests\n\n**Level:** line\n**State:** active\n**PM:** PM-x\n\n"
                      + TABLA + "\n" + SEP + "\n" + fila("D-2", "«mandato»", "in force") + "\n")
        epic = os.path.join(self.gestion, "epic-Q")
        os.makedirs(epic)
        self.escribir(os.path.join(epic, "STATUS.md"),
                      "# STATUS\n\n| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
                      "|---|---|---|---|---|---|---|\n"
                      "| QQ-7 | pm/tests | - | in progress | - | - | 2026-11-30 |\n")
        with mock.patch.object(roles, "po", return_value="PO"):
            po = focus.anchor_pm(self.foco, "PO")
            pm = focus.anchor_pm(self.foco, "PM-x")
        self.assertIn("Mapa de líneas", po)
        self.assertIn("QQ-7", po)
        self.assertIn("| tests | PM-x | active | QQ-7 |", po)
        self.assertNotIn("Mapa de líneas", pm)
        self.assertNotIn("QQ-7", pm)
        tabla = [l for l in po.splitlines() if l.startswith("| ")]
        self.assertLessEqual(len(tabla), focus.MAX_MAPA)
        # Calculado al imprimir: ningún archivo del foco guarda el mapa.
        self.assertNotIn("Mapa de líneas", self.leer(self.proyecto).decode("utf-8"))

    def test_reanclaje_por_diferencia_y_sid_nuevo_recibe_entera(self):
        self.proyecto_con([
            fila("D-1", "«objetivo-del-proyecto»", "in force", kind="objective"),
            fila("D-2", "«mandato-de-la-linea»", "in force")])
        self.escribir(os.path.join(self.foco, "lines", "mando.md"),
                      "# Línea\n\n**Level:** line\n**State:** active\n**PM:** PM-mando\n\n"
                      + TABLA + "\n" + SEP + "\n" + fila("D-3", "«ancla de mando»", "in force") + "\n")
        with pm_sessions.locked(self.buzon):
            reg = pm_sessions.registry(self.buzon)
            reg["PM-mando"] = {"harness": "doble", "id": "sid-1"}
            pm_sessions.save(self.buzon, reg)

        class Puerto:
            def __init__(self, sid):
                self.sid = sid
                self.enviados = []

            def encontrar(self, root, buzon):
                return self.sid

            def estado(self, sid):
                return {"estado": "inactiva", "desde": ""}

            def enviar(self, sid, texto):
                self.enviados.append((sid, texto))
                return True

        primero = Puerto("sid-1")
        inbox.send(self.buzon, "PM-mando", "PO", "[encargo] M-1 haz X")
        despertar.despertar(self.buzon, "PM-mando", crear=lambda h, r: primero)
        self.assertIn("objetivo-del-proyecto", primero.enviados[0][1])
        anotado = despertar._anclas_entregadas(self.buzon)["PM-mando"]["sid-1"]
        self.assertIn("D-1", anotado["filas"])
        self.assertEqual(anotado["filas"]["D-1"], "in force")

        with open(self.proyecto, encoding="utf-8") as f:
            texto = f.read()
        self.escribir(self.proyecto, texto.replace(
            fila("D-2", "«mandato-de-la-linea»", "in force"),
            fila("D-2", "«mandato-de-la-linea»", "executed (X-1)")))
        inbox.send(self.buzon, "PM-mando", "PO", "[encargo] M-2 haz Y")
        despertar.despertar(self.buzon, "PM-mando", crear=lambda h, r: primero)
        segundo = primero.enviados[1][1]
        self.assertIn("mandato-de-la-linea", segundo)
        self.assertNotIn("objetivo-del-proyecto", segundo)  # solo lo nuevo
        self.assertNotIn("ancla de mando", segundo)

        with pm_sessions.locked(self.buzon):
            reg = pm_sessions.registry(self.buzon)
            reg["PM-mando"] = {"harness": "doble", "id": "sid-2"}
            pm_sessions.save(self.buzon, reg)
        nuevo = Puerto("sid-2")
        inbox.send(self.buzon, "PM-mando", "PO", "[encargo] M-3 haz Z")
        despertar.despertar(self.buzon, "PM-mando", crear=lambda h, r: nuevo)
        self.assertIn("objetivo-del-proyecto", nuevo.enviados[0][1])  # sesión nueva: entera

    def test_aviso_al_po_no_se_repite_si_la_huella_no_cambia(self):
        self.proyecto_con([fila("D-1", "«objetivo»", "in force", kind="objective")])
        enviados = []

        def enviar(root, clase, remitente, texto):
            enviados.append((clase, remitente, texto))

        opciones = dict(enviar=enviar, archivar=lambda foco: ["1 movido"],
                        checar=lambda foco: ["flag-A", "flag-B"])
        primera = barrido.foco_coherente(self.gestion, self.buzon, **opciones)
        segunda = barrido.foco_coherente(self.gestion, self.buzon, **opciones)
        self.assertEqual(len(enviados), 1, enviados)
        self.assertEqual(enviados[0][0], "decision")
        self.assertIn("[aviso]", enviados[0][2])
        self.assertEqual(primera[-1], "foco: aviso al PO con 2 flags")
        self.assertEqual(segunda, ["foco: 1 movidos, 2 flags"])
        opciones["checar"] = lambda foco: ["flag-A", "flag-C"]
        barrido.foco_coherente(self.gestion, self.buzon, **opciones)
        self.assertEqual(len(enviados), 2)  # huella nueva sí avisa
        with open(os.path.join(self.buzon, barrido.FOCO_HUELLA), encoding="utf-8") as f:
            self.assertEqual(len(json.load(f)["huella"]), 64)


# BASE-SIN-TICKET: la main de la que partió FOCO-COHERENTE (R1 y R2), antes de este trabajo.
BASE_SIN_TICKET = "e527faedfe59c3026ff156cda4b4e435a8c35d7e"


class TamanoSinCrecerTest(unittest.TestCase):
    """R5: focus.py y sweep.py crecen a lo más 30 líneas sobre la main sin este ticket."""

    def lineas_base(self, ruta):
        for ref in (BASE_SIN_TICKET, "origin/main"):
            proc = subprocess.run(["git", "-C", REPO, "show", f"{ref}:scripts/{ruta}"],
                                  capture_output=True, text=True, timeout=120)
            if proc.returncode == 0:
                return len(proc.stdout.splitlines())
        self.fail(f"sin línea base para scripts/{ruta}: ni {BASE_SIN_TICKET} ni origin/main")

    @lento("git show de la main previa: la línea base del candado es un ref real")
    @integracion
    def test_foco_y_sweep_no_crecen_mas_de_30_lineas(self):
        for ruta in ("board/focus.py", "sweep/sweep.py"):
            with open(os.path.join(SCRIPTS, ruta), encoding="utf-8") as f:
                actual = len(f.read().splitlines())
            base = self.lineas_base(ruta)
            self.assertLessEqual(actual, base + 30, f"scripts/{ruta}: {actual} > {base}+30")


if __name__ == "__main__":
    unittest.main()
