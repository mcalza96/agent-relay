"""Candados FLUJO-PR-CANONICO: revisión en dos partes y mergear como chokepoint.

Unitarios con dobles por defecto (sin procesos reales); solo las clases
marcadas con @salta_en_rapido tocan git real (local, sin red: el origin del
fixture es un bare local).
"""
import importlib.util
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from dw import revision as dw_revision
from integracion import salta_en_rapido
from test_dev_worktree import DevWorktreeFixture
import dev_worktree as dw_cli
import relay


def _modulo_repo(nombre):
    """Carga hermética del .py junto a este archivo (igual que test_focus.py)."""
    ruta = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", nombre + ".py"))
    spec = importlib.util.spec_from_file_location(nombre + "_canonico", ruta)
    mod = importlib.util.module_from_spec(spec)
    sys.modules[nombre + "_canonico"] = mod
    spec.loader.exec_module(mod)
    return mod


focus = _modulo_repo("focus")

HEAD_A = "a" * 40
HEAD_B = "b" * 40
MAIN = "c" * 40


def buzon(root, quien="PO"):
    return patch.dict(os.environ, {"AGENT_RELAY_BUZON": quien})


class RevisionRegistrarTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = str(Path(self.tmp.name) / "gestion" / "inbox")
        os.makedirs(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def filas(self):
        ruta = Path(self.tmp.name) / "gestion" / ".sesiones" / "revisiones.jsonl"
        return [json.loads(l) for l in ruta.read_text().splitlines()]

    def test_aceptacion_ok_del_po_registra_fila(self):
        with buzon(self.root):
            fila = dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "ok",
                                         nota="limpieza: el test no probaba nada")
        self.assertEqual((fila["pr"], fila["head"], fila["parte"], fila["veredicto"], fila["por"]),
                         (1, HEAD_A, "aceptacion", "ok", "PO"))
        self.assertEqual(fila["nota"], "limpieza: el test no probaba nada")
        self.assertIn("fecha", fila)
        guardadas = self.filas()
        self.assertEqual(len(guardadas), 1)
        self.assertEqual(guardadas[0]["pr"], 1)

    def test_aceptacion_de_otro_buzon_falla(self):
        with buzon(self.root, "PM-test"):
            with self.assertRaisesRegex(ValueError, "solo la registra PO"):
                dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "ok")

    def test_tecnica_sin_aceptacion_falla(self):
        with buzon(self.root, "claude"):
            with self.assertRaisesRegex(ValueError, "exige una aceptaci.n ok del PO"):
                dw_revision.registrar(self.root, 1, HEAD_A, "tecnica", "ok")

    def test_tecnica_tras_aceptacion_ok_pasa(self):
        with buzon(self.root, "PO"):
            dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "ok")
        with buzon(self.root, "claude"):
            fila = dw_revision.registrar(self.root, 1, HEAD_A, "tecnica", "ok")
        self.assertEqual((fila["parte"], fila["por"]), ("tecnica", "claude"))

    def test_tecnica_de_otro_buzon_falla(self):
        with buzon(self.root, "PO"):
            dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "ok")
        with buzon(self.root, "PO"):
            with self.assertRaisesRegex(ValueError, "solo la registra claude"):
                dw_revision.registrar(self.root, 1, HEAD_A, "tecnica", "ok")

    def test_tecnica_tras_aceptacion_devuelta_falla(self):
        with buzon(self.root, "PO"):
            dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "devuelto")
        with buzon(self.root, "claude"):
            with self.assertRaisesRegex(ValueError, "exige una aceptaci.n ok del PO"):
                dw_revision.registrar(self.root, 1, HEAD_A, "tecnica", "ok")

    def test_ultima_aceptacion_manda(self):
        with buzon(self.root, "PO"):
            dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "ok")
            dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "devuelto")
        with buzon(self.root, "claude"):
            with self.assertRaisesRegex(ValueError, "exige una aceptaci.n ok del PO"):
                dw_revision.registrar(self.root, 1, HEAD_A, "tecnica", "ok")

    def test_por_incoherente_con_buzon_falla(self):
        with buzon(self.root, "PO"):
            with self.assertRaisesRegex(ValueError, "no coincide con AGENT_RELAY_BUZON"):
                dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "ok", por="claude")

    def test_sin_rol_falla(self):
        with patch.dict(os.environ, {"AGENT_RELAY_BUZON": ""}):
            with self.assertRaisesRegex(ValueError, "sin rol"):
                dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "ok")

    def test_validacion_de_campos(self):
        with buzon(self.root, "PO"):
            with self.assertRaisesRegex(ValueError, "--pr entero"):
                dw_revision.registrar(self.root, "x", HEAD_A, "aceptacion", "ok")
            with self.assertRaisesRegex(ValueError, "--head"):
                dw_revision.registrar(self.root, 1, "corto", "aceptacion", "ok")
            with self.assertRaisesRegex(ValueError, "--parte"):
                dw_revision.registrar(self.root, 1, HEAD_A, "reviso", "ok")
            with self.assertRaisesRegex(ValueError, "--veredicto"):
                dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "si")


class ExigirParTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = str(Path(self.tmp.name) / "gestion" / "inbox")
        os.makedirs(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def aceptar(self, head, nota=None):
        with buzon(self.root, "PO"):
            return dw_revision.registrar(self.root, 1, head, "aceptacion", "ok", nota=nota)

    def tecnica(self, head):
        with buzon(self.root, "claude"):
            return dw_revision.registrar(self.root, 1, head, "tecnica", "ok")

    def test_par_ok_exacta_devuelve_aceptacion_sin_git(self):
        acc = self.aceptar(HEAD_A, nota="motivo")
        self.tecnica(HEAD_A)
        with patch.object(dw_revision, "git", side_effect=AssertionError("sin git")):
            self.assertEqual(dw_revision._exigir_par(self.root, "/fake", 1, HEAD_A), acc)

    def test_sin_aceptacion_nombra_al_po(self):
        with patch.object(dw_revision, "git", side_effect=ValueError("sin repo")):
            with self.assertRaisesRegex(ValueError, "no trae aceptaci.n del PO"):
                dw_revision._exigir_par(self.root, "/fake", 1, HEAD_A)

    def test_aceptacion_devuelta_nombra_al_po(self):
        with buzon(self.root, "PO"):
            dw_revision.registrar(self.root, 1, HEAD_A, "aceptacion", "devuelto")
        with patch.object(dw_revision, "git", side_effect=ValueError("sin repo")):
            with self.assertRaisesRegex(ValueError, "aceptaci.n del PO devolvi"):
                dw_revision._exigir_par(self.root, "/fake", 1, HEAD_A)

    def test_sin_tecnica_nombra_a_claude(self):
        self.aceptar(HEAD_A)
        with patch.object(dw_revision, "git", side_effect=ValueError("sin repo")):
            with self.assertRaisesRegex(ValueError, "sin t.cnica de claude"):
                dw_revision._exigir_par(self.root, "/fake", 1, HEAD_A)

    def test_head_nuevo_con_cambio_propio_rechaza(self):
        self.aceptar(HEAD_A)
        self.tecnica(HEAD_A)
        # B trae un commit propio sobre A: log de primera ascendencia con 1 padre.
        def git_fake(repo, *args):
            if args[:2] == ("fetch", "origin"):
                return ""
            if args[:2] == ("rev-parse", "refs/remotes/origin/main"):
                return MAIN
            if args[0] == "log":
                return "d" * 40 + " " + HEAD_A
            raise AssertionError(args)
        with patch.object(dw_revision, "git", side_effect=git_fake), \
                patch.object(dw_revision, "_ancestor", return_value=True):
            with self.assertRaisesRegex(ValueError, "el head cambi."):
                dw_revision._exigir_par(self.root, "/fake", 1, HEAD_B)

    def test_autosync_limpio_hereda_el_par(self):
        acc = self.aceptar(HEAD_A)
        self.tecnica(HEAD_A)
        # B es un merge limpio de main sobre A: 2 padres, el segundo en main.
        merge = "e" * 40
        def git_fake(repo, *args):
            if args[:2] == ("fetch", "origin"):
                return ""
            if args[:2] == ("rev-parse", "refs/remotes/origin/main"):
                return MAIN
            if args[0] == "log":
                return f"{merge} {HEAD_A} {MAIN}"
            raise AssertionError(args)
        with patch.object(dw_revision, "git", side_effect=git_fake), \
                patch.object(dw_revision, "_ancestor", return_value=True):
            self.assertEqual(dw_revision._exigir_par(self.root, "/fake", 1, HEAD_B), acc)


class RevisionCliTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = str(Path(self.tmp.name) / "gestion" / "inbox")
        os.makedirs(self.root)

    def tearDown(self):
        self.tmp.cleanup()

    def test_revision_por_cli_registra(self):
        with buzon(self.root, "PO"):
            rc = dw_cli.main(["revision", self.root, "--pr", "1", "--head", HEAD_A,
                              "--parte", "aceptacion", "--veredicto", "ok"])
        self.assertEqual(rc, 0)
        filas = [json.loads(l) for l in
                 (Path(self.tmp.name) / "gestion" / ".sesiones" / "revisiones.jsonl").read_text().splitlines()]
        self.assertEqual((filas[0]["parte"], filas[0]["por"]), ("aceptacion", "PO"))

    def test_revision_por_cli_parte_invalida_sale_2(self):
        with buzon(self.root, "PO"):
            with self.assertRaises(SystemExit) as ctx:
                dw_cli.main(["revision", self.root, "--pr", "1", "--head", HEAD_A,
                             "--parte", "titul", "--veredicto", "ok"])
        self.assertEqual(ctx.exception.code, 2)


class InitUrgenciasTest(unittest.TestCase):
    def test_init_crea_buzon_pm_urgencias_e_idempotente(self):
        with tempfile.TemporaryDirectory() as temp:
            self.assertEqual(relay.main(["init", temp]), 0)
            buzon = Path(temp) / "inbox" / "PM-urgencias.md"
            self.assertTrue(buzon.is_file())
            self.assertIn("PM-urgencias", buzon.read_text())
            buzon.write_text("contenido previo\n")
            self.assertEqual(relay.main(["init", temp]), 0)
            self.assertEqual(buzon.read_text(), "contenido previo\n")

    def test_plantilla_status_trae_lane_urgencias(self):
        plantilla = Path(__file__).resolve().parents[2] / "templates" / "STATUS.md"
        self.assertIn("| urgencias |", plantilla.read_text())


class FocusUrgenciasTest(unittest.TestCase):
    CABECERA = "# T-1 titulo\n\n**clase:** %s\n**clase-validada:** %s\n**Lane:** %s\n"

    def gestion_con(self, lane, clase="bug", validada="PO"):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        raiz = Path(tmp.name)
        (raiz / "focus" / "lines").mkdir(parents=True)
        (raiz / "focus" / "PROJECT.md").write_text(
            "# Focus\n\n**Level:** project\n**State:** active\n\n## Objective\n\n> «g» (2026-01-01, D-1)\n\n"
            "## Directives in force\n\n| Id | Kind | Scope | Human's words | Date | Supersedes | Status |\n"
            "|---|---|---|---|---|---|---|\n| D-1 | objective | line | «g» | 2026-01-01 | — | in force |\n")
        (raiz / "epic-a" / "tickets").mkdir(parents=True)
        (raiz / "epic-a" / "tickets" / "T-1.md").write_text(self.CABECERA % (clase, validada, lane))
        return str(raiz / "focus")

    def test_bug_validado_fuera_de_urgencias_se_marca(self):
        flags = focus.check_dir(self.gestion_con("CORE"), 60)
        self.assertTrue(any("pertenece a urgencias" in f for f in flags), flags)

    def test_bug_validado_en_urgencias_pasa(self):
        for lane in ("urgencias", "urgencias (PM-urgencias)."):
            flags = focus.check_dir(self.gestion_con(lane), 60)
            self.assertEqual([f for f in flags if "urgencias" in f], [], lane)

    def test_mejora_fuera_de_urgencias_pasa(self):
        flags = focus.check_dir(self.gestion_con("CORE", clase="mejora", validada="PO"), 60)
        self.assertEqual([f for f in flags if "urgencias" in f], [])

    def test_bug_sin_validar_fuera_de_urgencias_pasa(self):
        flags = focus.check_dir(self.gestion_con("CORE", clase="bug", validada=""), 60)
        self.assertEqual([f for f in flags if "urgencias" in f], [])


@salta_en_rapido
class MergearRevisionTest(DevWorktreeFixture, unittest.TestCase):
    """El chokepoint con git real: mergear exige el par sobre el head exacto."""

    def setUp(self):
        DevWorktreeFixture.setUp(self)
        from dw import cierre as dw_cierre, entrega as dw_entrega, nucleo as dw_nucleo, \
            preview as dw_preview, registro as dw_registro
        import inbox as _inbox
        self.dw_cierre, self.dw_entrega = dw_cierre, dw_entrega
        self.dw_nucleo, self.dw_preview = dw_nucleo, dw_preview
        self.dw_registro, self.inbox = dw_registro, _inbox

    def base_mergear(self):
        e = self.launch()
        sha = self.commit(e)
        self.dw_entrega.deliver(str(self.root), e['id'], sha, e['directory'])
        self.register_pr(e, sha)
        self.dw_preview.register_preview(str(self.root), e['id'], 1, None, None, None, None)
        merges = []

        def gh_extra(*args):
            if args[:2] == ('pr', 'merge'):
                self.git('merge', '--ff-only', e['branch'])
                merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_extra
        return e, sha, merges

    def test_sin_revisiones_rechaza_que_nombra_al_po(self):
        e, sha, merges = self.base_mergear()
        with self.assertRaisesRegex(ValueError, 'no trae aceptaci.n del PO'):
            self.dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual(merges, [])

    def test_solo_aceptacion_rechaza_que_nombra_a_claude(self):
        e, sha, merges = self.base_mergear()
        dw_revision.registrar(str(self.root), 1, sha, "aceptacion", "ok", por="PO")
        with self.assertRaisesRegex(ValueError, 'sin t.cnica de claude'):
            self.dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual(merges, [])

    def test_par_ok_mergea_deja_fila_y_avisa_a_pm_y_claude(self):
        e, sha, merges = self.base_mergear()
        dw_revision.registrar(str(self.root), 1, sha, "aceptacion", "ok", por="PO")
        dw_revision.registrar(str(self.root), 1, sha, "tecnica", "ok", por="claude")
        with patch.object(self.dw_cierre, 'sync_main'):
            result = self.dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual((result['status'], len(merges)), ('closed', 1))
        filas = [json.loads(l) for l in
                 (self.root.parent / '.sesiones' / 'revisiones.jsonl').read_text().splitlines()]
        cierres = [f for f in filas if f.get('parte') == 'merge']
        self.assertEqual(len(cierres), 1)
        self.assertEqual(cierres[0]['integrado'], self.git('rev-parse', 'main'))
        avisos_pm = self.inbox.messages(str(self.root), 'PM-test')
        self.assertTrue(any('mergeado' in a.text for a in avisos_pm))
        avisos_claude = self.inbox.messages(str(self.root), 'claude')
        self.assertEqual(len(avisos_claude), 1)
        self.assertIn('PR #1 mergeado', avisos_claude[0].text)

    def test_head_con_cambio_propio_exige_reaceptar(self):
        e, sha, merges = self.base_mergear()
        dw_revision.registrar(str(self.root), 1, sha, "aceptacion", "ok", por="PO")
        dw_revision.registrar(str(self.root), 1, sha, "tecnica", "ok", por="claude")
        (Path(e['directory']) / 'resultado.txt').write_text('cambio propio\n')
        self.git('commit', '-qam', 'cambio propio', repo=e['directory'])
        nuevo = self.git('rev-parse', 'HEAD', repo=e['directory'])
        self.git('push', '-q', 'origin', e['branch'])
        self.register_pr(e, nuevo)
        with self.assertRaisesRegex(ValueError, 'cambios propios'):
            self.dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual(merges, [])

    def test_autosync_limpio_hereda_y_mergea(self):
        # Nota claude (punto 7.1): registrar-pr puede mover el head con un
        # merge limpio de main después de la aceptación; las revisiones de A
        # valen para B. El merge se hace fuera del worktree del pedido (como
        # el autosync de línea): el worktree sigue en A y el cierre pasa.
        import subprocess
        e, sha, merges = self.base_mergear()
        dw_revision.registrar(str(self.root), 1, sha, "aceptacion", "ok", por="PO")
        dw_revision.registrar(str(self.root), 1, sha, "tecnica", "ok", por="claude")
        (self.project / 'ajeno.txt').write_text('ajeno\n')
        self.git('add', 'ajeno.txt')
        self.git('commit', '-qm', 'main avanza')
        self.git('push', '-q', 'origin', 'main')
        self.git('push', '-q', 'origin', e['branch'])
        clon = self.base / 'sync-tmp'
        subprocess.run(['git', 'clone', '-q', str(self.base / 'origin.git'), str(clon)],
                       check=True, capture_output=True, text=True)
        subprocess.run(['git', '-C', str(clon), 'config', 'user.email', 't@t'],
                       check=True, capture_output=True)
        subprocess.run(['git', '-C', str(clon), 'config', 'user.name', 't'],
                       check=True, capture_output=True)
        subprocess.run(['git', '-C', str(clon), 'checkout', '-q', e['branch']],
                       check=True, capture_output=True, text=True)
        subprocess.run(['git', '-C', str(clon), 'merge', '-q', '--no-edit', '-m', 'sync',
                        'origin/main'], check=True, capture_output=True, text=True)
        nuevo = subprocess.run(['git', '-C', str(clon), 'rev-parse', 'HEAD'],
                               check=True, capture_output=True, text=True).stdout.strip()
        subprocess.run(['git', '-C', str(clon), 'push', '-q', 'origin', e['branch']],
                       check=True, capture_output=True, text=True)
        self.git('fetch', '-q', 'origin')
        self.register_pr(e, nuevo)

        def gh_sync(*args):
            if args[:2] == ('pr', 'merge'):
                self.git('merge', '--ff-only', f'origin/{e["branch"]}')
                self.git('push', '-q', 'origin', 'main')
                merges.append(args)
                return ''
            return json.dumps({'state': 'MERGED' if merges else 'OPEN',
                               'mergeCommit': {'oid': self.git('rev-parse', 'main')} if merges else None})
        self.gh_extra = gh_sync
        with patch.object(self.dw_cierre, 'sync_main'):
            result = self.dw_cierre.mergear(str(self.root), e['id'], None, str(self.database))
        self.assertEqual((result['status'], len(merges)), ('closed', 1))


if __name__ == "__main__":
    unittest.main()
