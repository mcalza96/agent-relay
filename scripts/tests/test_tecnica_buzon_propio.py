"""Candados TECNICA-BUZON-PROPIO: buzón técnico propio y firma sola sin UI.

1. Sin `asistente_dueno`, el asistente es el buzón declarado del PO, no el técnico.
2. Con `asistente_dueno = "C"`, gana C.
3. Un buzón declarado para `tecnica` está gestionado (`managed`), pero `es_pm`
   sigue falso.
4. `registrar-pr` sin UI encarga solo al buzón técnico; el PO no tiene fila ni
   despertar (clase `estado` = `consultable`). Con UI encarga a ambos.
5. Sin UI basta la firma técnica; la firma del PO no alcanza.
6. Con UI una sola firma no alcanza y el error nombra el rol que falta.
7. Con po y técnica en el mismo buzón la política no cambia.
8. `medir rojos-post-merge` cuenta PRs firmadas (con/sin UI) y rojos heredados
   sin escribir en `aprobaciones.jsonl`.
9. Estructural: `al_dueno.asistente` no elige el asistente con `roles.tecnica`.
"""

import argparse
import ast
import contextlib
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.join(HERE, "..")
sys.path.insert(0, SCRIPTS)

import messaging.to_owner as al_dueno  # noqa: E402
import core.config as gestion  # noqa: E402
import messaging.mailbox as inbox  # noqa: E402
import observe.measure as medir  # noqa: E402
import wakeup.sessions as pm_sessions  # noqa: E402
import core.roles as roles  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
from worktree import approvals as aprobaciones; from worktree import register as registro  # noqa: E402
from config_fixture import config_local  # CONFIG-FIXTURES: helper único
from integracion import integracion  # noqa: E402 -- RUST-61: politica/ui deciden en el binario real
from worktree_fixture import lento  # noqa: E402 -- RUST-61: politica/ui deciden en el binario real

HEAD = "a" * 40
DOS_BUZONES = '[roles.po]\nbuzon = "A"\n[roles.tecnica]\nbuzon = "B"\n'


class Temporal(unittest.TestCase):
    """Tempdir con configuración de gestión escribible."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.base = Path(self.tmp.name)
        self.gestion = self.base / "gestion"
        self.root = self.gestion / "inbox"
        self.root.mkdir(parents=True)
        self.project = self.base / "app"
        self.project.mkdir()

    def config_gestion(self, texto):
        config_local(self.gestion).write_text(texto, encoding="utf-8")

    def config_project(self, extra=""):
        config_local(self.project).write_text(
            f'gestion = "{self.gestion}"\n'
            'merge_autoriza = ["po", "tecnica"]\n'
            'merge_autoriza_sin_ui = ["tecnica"]\n' + extra,
            encoding="utf-8")


class AsistenteTest(Temporal):
    def test_asistente_por_defecto_es_el_po(self):
        # Candado 1: con po=A y tecnica=B, y sin la clave, vuelve A (no B).
        self.config_gestion(DOS_BUZONES)
        self.assertIsNone(gestion.asistente_dueno(str(self.gestion)))
        self.assertEqual(al_dueno.asistente(str(self.root)), "A")

    def test_clave_explicita_gana_al_po(self):
        # Candado 2: asistente_dueno="C" gana sobre el buzón del PO.
        self.config_gestion('asistente_dueno = "C"\n' + DOS_BUZONES)
        self.assertEqual(al_dueno.asistente(str(self.root)), "C")

    def test_sin_po_resoluble_falla_cerrado(self):
        with patch.object(roles, "po", return_value=""):
            with self.assertRaisesRegex(ValueError, "no se inventa"):
                al_dueno.asistente(str(self.root))


class BuzonGestionadoTest(Temporal):
    def test_tecnica_gestionado_pero_no_es_pm(self):
        # Candado 3: B se despierta; es_pm(B) sigue falso.
        self.config_gestion(DOS_BUZONES)
        with patch.object(gestion, "raiz_gestion", return_value=str(self.gestion)):
            self.assertTrue(pm_sessions.managed("B"))
            self.assertTrue(pm_sessions.managed("A"))
            self.assertFalse(roles.es_pm("B"))  # el técnico no es PM
            self.assertTrue(roles.es_pm("A"))  # el PO sigue siéndolo
            self.assertTrue(roles.es_pm("PM-linea"))


@integracion  # RUST-61: register_pr/politica deciden en el binario real
@lento("politica y ui de la PR en el binario relay")
class RegistrarPrTest(Temporal):
    def setUp(self):
        super().setUp()
        self.config_gestion(DOS_BUZONES)
        self.config_project("ui = false\n")
        (self.root / ".lanzar").mkdir(parents=True, exist_ok=True)
        (self.root / ".lanzar" / "PID.delivery").write_text(json.dumps({
            "id": "PID", "ticket": "PID", "project": str(self.project),
            "gestion": str(self.gestion), "pr": 7, "pr_head": HEAD,
            "status": "delivered",
        }), encoding="utf-8")
        self.entrada = {"id": "PID", "project": str(self.project)}
        self.datos = {"pr": 7, "pr_repo": "owner/app", "pr_head": HEAD,
                      "commit": HEAD}
        for objetivo, valor in (("gestion.raiz_gestion", str(self.gestion)),
                                ("pr_watch._already_delivered", False),
                                ("barrido.linea_aviso_pr", "PR 7 lista")):
            p = patch(objetivo, return_value=valor)
            p.start()
            self.addCleanup(p.stop)

    def avisar(self):
        return registro._avisar_pr_al_po(str(self.root), self.entrada, self.datos)

    def test_sin_ui_encargo_solo_a_la_firma_tecnica(self):
        # Candado 4: una fila en B, cero en A; el PO solo ve estado consultable.
        self.avisar()
        tecnica = inbox.messages(str(self.root), "B")
        po = inbox.messages(str(self.root), "A")
        self.assertEqual(len(tecnica), 1)
        self.assertIn("[encargo]", tecnica[0].text)
        self.assertIn("{clase:firma}", tecnica[0].text)
        self.assertEqual(po, [])
        self.assertEqual(ruteo.modo_de("estado"), "consultable")
        self.assertTrue((self.gestion / ".sesiones" / "estado-avisos.jsonl").is_file())

    def test_con_ui_encargo_a_po_y_tecnica(self):
        self.config_project()  # sin `ui = false`: se asume UI (fail closed)
        self.avisar()
        self.assertEqual(len(inbox.messages(str(self.root), "A")), 1)
        self.assertEqual(len(inbox.messages(str(self.root), "B")), 1)


@integracion  # RUST-61: exigir/politica deciden en el binario real
@lento("politica y ui de la PR en el binario relay")
class FirmasTest(Temporal):
    def setUp(self):
        super().setUp()
        self.config_gestion(DOS_BUZONES)
        self.config_project()

    def add(self, por):
        ruta = self.gestion / ".sesiones" / "aprobaciones.jsonl"
        ruta.parent.mkdir(parents=True, exist_ok=True)
        with ruta.open("a", encoding="utf-8") as archivo:
            archivo.write(json.dumps({"pr": 7, "sha": HEAD, "por": por}) + "\n")

    def exigir(self, *, ui):
        with patch.object(gestion, "raiz_gestion", return_value=str(self.gestion)):
            return aprobaciones.exigir(str(self.project), str(self.root), 7, HEAD, ui=ui)

    def test_sin_ui_basta_firma_tecnica_y_no_basta_la_del_po(self):
        # Candado 5: la verificación de firmas de `mergear`.
        self.add("tecnica")
        self.exigir(ui=False)  # pasa
        (self.gestion / ".sesiones" / "aprobaciones.jsonl").unlink()
        self.add("po")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones tecnica"):
            self.exigir(ui=False)

    def test_con_ui_una_firma_rechaza_y_nombra_el_rol_que_falta(self):
        # Candado 6.
        self.add("tecnica")
        with self.assertRaisesRegex(ValueError, "faltan aprobaciones po"):
            self.exigir(ui=True)
        self.add("po")
        self.exigir(ui=True)  # con las dos pasa

    def test_mismo_buzon_no_cambia_la_politica(self):
        # Candado 7: la config de hoy (po == tecnica) sigue igual.
        self.config_gestion('[roles.po]\nbuzon = "claude"\n[roles.tecnica]\nbuzon = "claude"\n')
        with patch.object(gestion, "raiz_gestion", return_value=str(self.gestion)):
            self.assertEqual(aprobaciones.politica(str(self.project), ui=False), ["tecnica"])
            self.assertEqual(aprobaciones.politica(str(self.project), ui=True),
                             ["po", "tecnica"])
            self.assertEqual(aprobaciones._roles_de_buzon(str(self.gestion), "claude"),
                             frozenset({"po", "tecnica"}))


class MedirTest(Temporal):
    def setUp(self):
        super().setUp()
        self.sesiones = self.gestion / ".sesiones"
        self.sesiones.mkdir(parents=True)
        self.aprobaciones = self.sesiones / "aprobaciones.jsonl"

    def fixture(self):
        filas = []
        for pr, roles_firma in ((1, ("tecnica",)), (2, ("tecnica",)),
                                (3, ("po", "tecnica"))):
            for rol in roles_firma:
                filas.append({"pr": pr, "sha": f"{pr:040x}", "por": rol,
                              "fecha": "2026-11-28T12:00:00+00:00"})
        self.aprobaciones.write_text(
            "".join(json.dumps(f, ensure_ascii=False) + "\n" for f in filas),
            encoding="utf-8")
        (self.sesiones / "gates.jsonl").write_text(json.dumps({
            "inicio": "2026-11-29T10:00:00-03:00", "pr": 2, "etapa": "mergear",
            "resultado": "rojo", "rojo_heredado": ["test_heredado"],
        }, ensure_ascii=False) + "\n", encoding="utf-8")

    def afirmar_subcommand(self):
        # Sin el fix, `main` no conoce `rojos-post-merge` y termina en
        # SystemExit(2) (error). Afirmar la existencia del subcomando en el
        # parser antes de llamar a `main` convierte eso en fallo por aserción.
        sub = next((a for a in medir._parser()._actions
                    if isinstance(a, argparse._SubParsersAction)), None)
        self.assertIsNotNone(sub, "medir no registra subcomandos")
        self.assertIn("rojos-post-merge", sub.choices)

    def test_tres_merges_dos_sin_ui_uno_con_ui_y_un_rojo(self):
        # Candado 8: cuenta 3, 2, 1 y 1; aprobaciones byte a byte igual.
        # `getattr` + `assertIsNotNone`: sin el fix es fallo de aserción, no error.
        medir_rojos_post_merge = getattr(medir, "medir_rojos_post_merge", None)
        self.assertIsNotNone(medir_rojos_post_merge)
        self.fixture()
        antes = self.aprobaciones.read_bytes()
        r = medir_rojos_post_merge(str(self.gestion), "2026-11-27", "2026-11-30")
        self.assertEqual((r["total"]["merges"], r["total"]["sin_ui"],
                          r["total"]["con_ui"], r["total"]["rojos_heredados"]),
                         (3, 2, 1, 1))
        self.assertEqual(self.aprobaciones.read_bytes(), antes)
        self.assertEqual(r["por_dia"]["2026-11-28"]["firmas"],
                         {"po": 1, "tecnica": 3})

    def test_subcommand_rojos_post_merge(self):
        self.afirmar_subcommand()
        self.fixture()
        salida = io.StringIO()
        with contextlib.redirect_stdout(salida):
            rc = medir.main(["rojos-post-merge", str(self.gestion),
                             "--desde", "2026-11-27", "--hasta", "2026-11-30", "--json"])
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(salida.getvalue())["total"]["merges"], 3)

    def test_ventana_invertida_sale_2(self):
        self.afirmar_subcommand()
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            rc = medir.main(["rojos-post-merge", str(self.gestion),
                             "--desde", "2026-11-30", "--hasta", "2026-11-27"])
        self.assertEqual(rc, 2)
        self.assertIn("ventana invertida", err.getvalue())


class EstructuralTest(unittest.TestCase):
    def test_asistente_no_elige_con_roles_tecnica(self):
        # Candado 9: `asistente` no llama a roles.tecnica; el módulo puede
        # seguir usándola para el resumen de escalado al rol técnico.
        arbol = ast.parse(Path(al_dueno.__file__).read_text(encoding="utf-8"))
        fn = next(n for n in arbol.body
                  if isinstance(n, ast.FunctionDef) and n.name == "asistente")
        halladas = []
        for nodo in ast.walk(fn):
            if not isinstance(nodo, ast.Call):
                continue
            f = nodo.func
            if (isinstance(f, ast.Attribute) and f.attr == "tecnica"
                    and isinstance(f.value, ast.Name) and f.value.id == "roles"):
                halladas.append(f.attr)
        self.assertEqual(halladas, [])


if __name__ == "__main__":
    unittest.main()
