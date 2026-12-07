"""ESTADO-SIN-RETROCESO: `registrar-pr` da rojo si la PR retrocede un cerrado.

Candados: con el `estado_derivado` de 1d9e0ea sobre recibos
[closed en main, descartado] el freno da rojo; con el de main, verde.
`--estado-ok` deja pasar y queda en la nota; la gestión vacía registra 0
comparados. Los candados históricos materializan los refs con dobles; los de la
enmienda M-1391 usan `git` real sobre un árbol con config. Ninguno toca la
gestión real ni corre la suite completa.
"""
from __future__ import annotations

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
import repo_base  # noqa: E402
import board.focus as focus  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
import board.status as status  # noqa: E402
import wakeup.wake_loop as wake_nucleo  # noqa: E402
import worktree.register as despliegue  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402
from worktree import approvals as dw_aprobaciones  # noqa: E402
from worktree import state as dw_nucleo  # noqa: E402
from worktree import register as dw_registro  # noqa: E402
from core.paths import script  # noqa: E402 -- fuente real del módulo movido
from core.records import estado_pedido  # CORTE-CAPAS-BOARD: el predicado vive en capa 0

ORIGEN = HERE.parents[2]
CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")
FILA = "| FRONTERA-UNICA título | PM-x | — | closed 2026-11-25 | PM-x | - | 2026-11-25 |\n"
HEAD = "b" * 40

# `estado_derivado` de 1d9e0ea (antes de ESTADO-SIN-DESCARTADOS): toma
# `entregas[-1]` sin descartar el recibo terminal, así que el `descartado`
# posterior desplaza al `closed` en main y deriva `in progress`.
VIEJO = '''def estado_derivado(ticket: str, gr: str, root: str | None = None) -> str:
    """Único cálculo del estado de un ticket, desde recibos y `origin/main`.

    `in progress`: pedido vivo (ESTADO-PEDIDO) o entrega sin integrar y sin PR;
    `reported`: PR registrada abierta; `closed`: última parte en main;
    `pending`: ninguna. Un estado manual escrito a mano gana siempre.
    """
    import core.records as wake_nucleo  # CORTE-CAPAS-BOARD: el predicado de vida vive en capa 0

    filas = cierre_auto._filas(gmod.raiz_gestion(gr), ticket)
    escrito = estado_de(filas[0][2][3]) if filas else None
    if escrito in MANUALES:
        return escrito
    root = root or _root(gr)
    # API nueva de `status.recibos`: triple (id, datos, lanzamiento) y solo
    # entregas. Para simular 1d9e0ea se necesita el recibo `descartado` que la
    # API nueva ya no devuelve: se reconstruye con el lector único del núcleo
    # y los dos filtros que aplicaba el `recibos` de esa ref.
    from core.records import recibos as _leer  # CORTE-CAPAS-MAILBOX: el lector único en capa 0
    entregas = []
    for pid, datos, _ in _leer(root):
        if datos.get("status") in ("superseded", "dropped"):
            continue
        if datos.get("ticket") != ticket and cierre_auto.ticket_de_pedido(pid) != ticket:
            continue
        entregas.append((pid, datos, {}))
    vivos = []
    ids = {pid for pid, _, _ in entregas}
    import core.records as inbox  # CORTE-CAPAS-MAILBOX: los lanzamientos viven en capa 0
    for entry in inbox.launch_records(root):
        if entry.get("ticket") != ticket or entry.get("id") in ids:
            continue
        if wake_nucleo.vivo_para(wake_nucleo.estado_pedido(entry, root), cupo=False):
            vivos.append(entry)
    if vivos:
        return "in progress"
    if entregas:
        vigente = entregas[-1][1]
        puesto = en_main(vigente)
        if not puesto and "pr" not in vigente:
            return "in progress"
        if not puesto and "pr" in vigente:
            return "reported"
        declaradas = partes(gr, ticket)
        if puesto and len(entregas) >= (len(declaradas) or 1):
            return "closed"
    # Gracia de migración: sin ningún recibo ni pedido vivo, un `closed` o
    # `reported` escrito no se deshace (sus recibos pudieron archivarse).
    # `in progress`/`pending` sí se recalculan: no retienen archivos muertos.
    if not entregas and not vivos and escrito in ("closed", "reported"):
        return escrito
    return "pending"
'''


def _copiar_scripts(destino: str, viejo: bool = False) -> None:
    """Copia el `scripts/` real al destino; `viejo` sustituye `estado_derivado`."""
    os.makedirs(os.path.join(destino, "scripts"), exist_ok=True)
    for nombre in os.listdir(ORIGEN):
        if nombre.endswith(".py"):
            shutil.copy2(ORIGEN / nombre, os.path.join(destino, "scripts", nombre))
    for sub in os.listdir(ORIGEN):  # paquetes (dw, core, …): el árbol real, sin tests
        if sub not in ("tests", "__pycache__") and (ORIGEN / sub).is_dir():
            shutil.copytree(ORIGEN / sub, os.path.join(destino, "scripts", sub),
                            dirs_exist_ok=True, ignore=shutil.ignore_patterns("__pycache__"))
    if viejo:
        ruta = os.path.join(destino, "scripts", script("status").relative_to(ORIGEN))
        fuente = Path(ruta).read_text(encoding="utf-8")
        inicio = fuente.index("def estado_derivado(")
        fin = fuente.index("\ndef ", inicio + 1)
        Path(ruta).write_text(fuente[:inicio] + VIEJO + "\n" + fuente[fin + 1:],
                              encoding="utf-8")


@integracion
@lento('git real y dos subprocesos de Python: deriva con el código de cada ref')
class EstadoSinRetrocesoTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.tmp_codigo = tempfile.TemporaryDirectory()
        cls.tpl_main = os.path.join(cls.tmp_codigo.name, "tpl-main")
        cls.tpl_head = os.path.join(cls.tmp_codigo.name, "tpl-head")
        _copiar_scripts(cls.tpl_main)
        _copiar_scripts(cls.tpl_head, viejo=True)
        # Repo git mínimo compartido: se clona por test sin lanzar git.
        tpl_repo = os.path.join(cls.tmp_codigo.name, "tpl-repo")
        repo_base.clonar(tpl_repo)
        repo_base.escribir_config(
            tpl_repo, "[user]\n\temail = t@t.cl\n\tname = T\n")
        Path(tpl_repo, "f").write_text("x", encoding="utf-8")
        repo_base.ejecutar(tpl_repo, "add", "f")
        repo_base.ejecutar(tpl_repo, "commit", "-qm", "entrega")
        sha = repo_base.ejecutar(tpl_repo, "rev-parse", "HEAD")
        repo_base.ejecutar(tpl_repo, "update-ref", "refs/remotes/origin/main", sha)
        cls.tpl_repo = tpl_repo
        cls.tpl_sha = sha

    @classmethod
    def tearDownClass(cls):
        cls.tmp_codigo.cleanup()

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.main_code = self.tpl_main
        self.head_code = os.path.join(self.tmp.name, "head")
        shutil.copytree(self.tpl_head, self.head_code)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / "epic-x" / "tickets").mkdir(parents=True)
        self.proj = base / "app"
        repo_base.clonar(self.proj, origen=self.tpl_repo)
        self.sha = self.tpl_sha
        self.pedido = {"id": "G-1", "project": str(self.proj), "pr": 7,
                       "ticket": "FRONTERA-UNICA", "request_id": "T--PM-x--001",
                       "root": str(self.root), "observado": {"pr_head": HEAD},
                       "data": {}, "estado_ok": None, "espera_s": 0.0}
        self.codigos = []
        parches = [
            mock.patch.object(dw_nucleo, "_entry", return_value={"ticket": "FRONTERA-UNICA"}),
            mock.patch.object(dw_nucleo, "_ruta_ticket", return_value=str(self.gestion / "t.md")),
            mock.patch.object(focus, "clase_ticket", return_value="mejora"),
            mock.patch.object(pr_watch, "pull_identity", return_value={"pr_head": HEAD}),
            mock.patch.object(dw_registro, "completar", return_value={}),
            mock.patch.object(dw_registro, "_cambia_matriz_harness", return_value=False),
            mock.patch.object(despliegue, "_cupo_despliegue", return_value=1),
            mock.patch.object(status, "_codigo_ref", side_effect=self._codigo_ref),
        ]
        self.entrar = contextlib.ExitStack()
        self.addCleanup(self.entrar.close)
        for parche in parches:
            self.entrar.enter_context(parche)

    def _git(self, *args):
        res = subprocess.run(["git", "-C", str(self.proj), *args],
                             capture_output=True, text=True, check=True)
        return res.stdout.strip()

    def _codigo_ref(self, project, ref, destino):
        self.codigos.append(ref)
        fuente = self.main_code if ref == self.sha else self.head_code
        shutil.copytree(fuente, destino)
        return os.path.join(destino, "scripts")

    def _frenar(self):
        """El freno que corre `registrar-pr` (sin suite): `(ok|rojo|error, nota)`."""
        return status.frenar(str(self.proj), HEAD, str(self.root), self.sha,
                             self.pedido["estado_ok"])

    def tablero(self, fila=FILA):
        (self.gestion / "epic-x" / "STATUS.md").write_text(CABECERA + fila,
                                                            encoding="utf-8")

    def recibo(self, ticket, commit, estado):
        n = len(list((self.root / ".lanzar").glob("*.delivery"))) + 1
        pid = f"{ticket}--PM-x--2026112512000{n}"
        datos = {"id": pid, "ticket": ticket, "project": str(self.proj),
                 "commit": commit, "status": estado, "gestion": str(self.gestion)}
        (self.root / ".lanzar" / f"{pid}.delivery").write_text(json.dumps(datos),
                                                               encoding="utf-8")

    def test_rojo_con_estado_viejo_y_verde_con_el_de_main(self):
        self.tablero()
        self.recibo("FRONTERA-UNICA", self.sha, "closed")
        self.recibo("FRONTERA-UNICA", None, "descartado")
        # El head trae el estado_derivado de 1d9e0ea: retroceso → rojo.
        estado, detalle = self._frenar()
        self.assertEqual(estado, "rojo")
        self.assertIn("comparados=1", detalle)
        self.assertIn("retrocedidos=1", detalle)
        self.assertIn("FRONTERA-UNICA", detalle)
        # Con el código de main (sin el bug) el mismo caso pasa.
        _copiar_scripts(self.head_code)
        estado, detalle = self._frenar()
        self.assertEqual(estado, "ok", detalle)
        self.assertIn("comparados=1", detalle)
        self.assertIn("retrocedidos=0", detalle)

    def test_estado_ok_deja_pasar_y_queda_en_la_fila(self):
        self.tablero()
        self.recibo("FRONTERA-UNICA", self.sha, "closed")
        self.recibo("FRONTERA-UNICA", None, "descartado")
        self.pedido["estado_ok"] = "OK del PO M-1: cierre intencional"
        estado, detalle = self._frenar()
        self.assertEqual(estado, "ok", detalle)
        self.assertIn("retrocedidos=1", detalle)
        self.assertIn("estado-ok=OK del PO M-1: cierre intencional", detalle)

    def test_gestion_vacia_pasa_y_registra_cero_comparados(self):
        estado, detalle = self._frenar()
        self.assertEqual(estado, "ok", detalle)
        self.assertEqual(self.codigos, [])  # sin tickets no se materializa código
        self.assertIn("comparados=0 retrocedidos=0", detalle)

    def test_pedido_vivo_no_se_compara(self):
        self.tablero()
        self.recibo("FRONTERA-UNICA", self.sha, "closed")
        self.recibo("FRONTERA-UNICA", None, "descartado")
        (self.root / ".lanzar" / "log").write_text(
            json.dumps({"id": "otro", "ticket": "FRONTERA-UNICA",
                        "ts": "2026-11-26T00:00:00+00:00"}) + "\n", encoding="utf-8")
        with mock.patch.object(wake_nucleo, "vivo_para", return_value=True):
            estado, detalle = self._frenar()
        self.assertEqual(estado, "ok", detalle)
        self.assertIn("comparados=0 retrocedidos=0", detalle)

    def test_main_sin_comando_se_omite_con_constancia(self):
        self.tablero()
        self.recibo("FRONTERA-UNICA", self.sha, "closed")
        self.recibo("FRONTERA-UNICA", None, "descartado")
        # main sin el modo (1d9e0ea): el gate se salta y lo dice en la fila.
        def sin_comando(project, ref, destino):
            self.codigos.append(ref)
            fuente = self.head_code if ref == self.sha else self.main_code
            shutil.copytree(fuente, destino)
            if ref == self.sha:  # main es anterior al modo: no lo trae
                ruta = os.path.join(destino, "scripts", script("status").relative_to(ORIGEN))
                texto = Path(ruta).read_text(encoding="utf-8")
                texto = texto.replace("def sin_retroceso(", "def _sin_retroceso(")
                texto = texto.replace('"sin-retroceso"', '"retroceso-mode"')
                Path(ruta).write_text(texto, encoding="utf-8")
            return os.path.join(destino, "scripts")

        with mock.patch.object(status, "_codigo_ref", side_effect=sin_comando):
            estado, detalle = self._frenar()
        self.assertEqual(estado, "ok", detalle)
        self.assertIn("no trae status.py sin-retroceso", detalle)
        self.assertIn("comparados=0", detalle)

    def test_cli_sale_rojo_con_retroceso_y_verde_sin_el(self):
        self.tablero()
        self.recibo("FRONTERA-UNICA", self.sha, "closed")
        self.recibo("FRONTERA-UNICA", None, "descartado")
        argv = ["sin-retroceso", str(self.proj), HEAD, str(self.root),
                "--main", self.sha]
        with contextlib.redirect_stdout(io.StringIO()) as salida:
            codigo = status.main(argv)
        self.assertEqual(codigo, 1)
        self.assertIn("RETROCESO FRONTERA-UNICA", salida.getvalue())
        self.assertIn("comparados=1 retrocedidos=1", salida.getvalue())
        _copiar_scripts(self.head_code)
        with contextlib.redirect_stdout(io.StringIO()) as salida:
            codigo = status.main(argv)
        self.assertEqual(codigo, 0)
        self.assertIn("comparados=1 retrocedidos=0", salida.getvalue())

    def test_estado_ok_queda_en_el_recibo_con_firma(self):
        path = dw_nucleo.receipt(self.root, self.pedido["request_id"])
        datos = {"id": self.pedido["request_id"], "status": "delivered"}
        from messaging.store import escribir_estado
        escribir_estado(str(path), datos)
        with mock.patch.object(dw_aprobaciones, "_sesion_firma",
                               return_value=("PM-x", "claude", "ses-1")):
            status.registrar_ack(
                str(self.root), self.pedido["request_id"], "estado_ok", "OK del PO M-1: x")
        guardado = json.loads(path.read_text(encoding="utf-8"))
        self.assertEqual(guardado["estado_ok"], "OK del PO M-1: x")
        self.assertEqual(guardado["estado_ok_firma"],
                         {"buzon": "PM-x", "harness": "claude", "sesion": "ses-1"})


@integracion
@lento('git real y dos subprocesos: el hijo ancla la config por __file__, no por cwd')
class EstadoSinRetrocesoArbolRealTest(unittest.TestCase):
    """Enmienda M-1391: sin dobles de `_codigo_ref`, árbol real y config del proyecto."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        base = Path(self.tmp.name)
        self.gestion = base / "gestion"
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.gestion / "epic-x").mkdir(parents=True)
        (self.gestion / "epic-x" / "STATUS.md").write_text(
            CABECERA + FILA, encoding="utf-8")
        # Sin `session` el hijo nunca llega a `devs_procesados` y no importa
        # `lanzar`: el bug de config quedaría sin ejercitar.
        (self.root / ".lanzar" / "log").write_text(
            json.dumps({"id": "G-1", "ticket": "FRONTERA-UNICA",
                        "session": "ses-1",
                        "ts": "2026-11-28T00:00:00+00:00"}) + "\n",
            encoding="utf-8")
        # El pedido se cuenta en el paralelo: en el padre se decide rápido;
        # el hijo sí recorre el predicado real y necesita la config del árbol.
        # CORTE-CAPAS-BOARD: `status._tickets_sin_pedido_vivo` trae el predicado
        # desde core.records; el doble se reapunta a la casa que usa el llamador.
        from core import records
        parche = mock.patch.object(records, "estado_pedido",
                                   return_value="desconocido")
        self.entrar = contextlib.ExitStack()
        self.addCleanup(self.entrar.close)
        self.entrar.enter_context(parche)

    @classmethod
    def setUpClass(cls):
        cls.tmp_plantilla = tempfile.TemporaryDirectory(prefix="estado-arbol-plantilla-")
        ignora = shutil.ignore_patterns("__pycache__", "*.pyc", "tests")
        cls.tpl_sha = {}
        for nombre, roto in (("sano", False), ("roto", True)):
            arbol = os.path.join(cls.tmp_plantilla.name, nombre)
            os.makedirs(arbol)
            subprocess.run(["git", "init", "-q", "-b", "main", arbol],
                           check=True, capture_output=True)
            shutil.copytree(ORIGEN, os.path.join(arbol, "scripts"), ignore=ignora)
            shutil.copytree(ORIGEN.parent / "adapters",
                            os.path.join(arbol, "adapters"), ignore=ignora)
            cfg = Path(arbol) / ".agent-relay"
            cfg.mkdir()
            shutil.copy2(ORIGEN.parent / ".agent-relay" / "proyecto.toml",
                         cfg / "proyecto.toml")
            if roto:
                ruta = Path(arbol) / "scripts" / script("status").relative_to(ORIGEN)
                fuente = ruta.read_text(encoding="utf-8")
                # CORTE-CAPAS-BOARD: el predicado de vida bajó a core.records.
                ancla = f"    from core.records import {estado_pedido.__name__}  # CORTE-CAPAS-BOARD: capa 0\n"
                assert ancla in fuente
                ruta.write_text(
                    fuente.replace(
                        ancla,
                        "    raise RuntimeError('RUIDO-' * 60 + 'MARCA-ULTIMA-LINEA')\n" + ancla,
                        1), encoding="utf-8")
            repo_base.escribir_config(
                arbol, "[user]\n\temail = t@t.cl\n\tname = T\n")
            repo_base.ejecutar(arbol, "add", "-A")
            repo_base.ejecutar(arbol, "commit", "-qm", "arbol real")
            cls.tpl_sha[nombre] = repo_base.ejecutar(arbol, "rev-parse", "HEAD")

    @classmethod
    def tearDownClass(cls):
        cls.tmp_plantilla.cleanup()

    def _git(self, *args):
        res = subprocess.run(["git", "-C", self.proyecto, *args],
                             capture_output=True, text=True, check=True)
        return res.stdout.strip()

    def _repo(self, *, roto: bool = False) -> str:
        """Repo git temporal con `scripts/` real y la config del proyecto."""
        nombre = "roto" if roto else "sano"
        # Sin `tests/`: el materializador y los hijos solo importan `scripts/`.
        self.proyecto = os.path.join(self.tmp.name, "app")
        repo_base.clonar(self.proyecto,
                         origen=os.path.join(self.tmp_plantilla.name, nombre))
        self.sha = self.tpl_sha[nombre]
        return self.proyecto

    def test_sin_doble_sobre_repo_temporal(self):
        project = self._repo()
        estado, nota = status.frenar(project, self.sha, str(self.root), self.sha, None)
        self.assertEqual(estado, "ok", nota)
        self.assertIn("comparados=1 retrocedidos=0", nota)
        # El materializador trae el árbol completo: la config vive fuera de scripts/.
        codigo = status._codigo_ref(project, self.sha,
                                    os.path.join(self.tmp.name, "extraido"))
        self.assertTrue(os.path.isfile(
            os.path.join(os.path.dirname(codigo), ".agent-relay", "proyecto.toml")))

    def test_hijo_que_revienta_nota_infra(self):
        project = self._repo(roto=True)
        estado, nota = status.frenar(project, self.sha, str(self.root), self.sha, None)
        self.assertEqual(estado, "error", nota)
        self.assertIn("ESTADO-SIN-RETROCESO-ERROR", nota)
        self.assertIn("MARCA-ULTIMA-LINEA", nota)  # última línea, no stderr[:300]
        self.assertNotIn("repite con --estado-ok", nota)  # no es retroceso real


if __name__ == "__main__":
    unittest.main()
