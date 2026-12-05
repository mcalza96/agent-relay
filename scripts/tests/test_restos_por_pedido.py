"""RESTOS-POR-PEDIDO: todo pedido que no se integra termina en un estado final
y sin worktree, rama ni candado.

Candados sobre repositorios git temporales y gestión temporal (`dw_fixture`):
nigún caso toca el checkout real ni `~/.scrum-worktrees`. Los conteos son
literales: recibos, worktrees, ramas `dev/*` y entradas `locked`.
"""
import json
import os
import shutil
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import dw_fixture as fixtures
from integracion import integracion
from worktree_fixture import lento

import harness
import board.status as status
from sweep import stale_worktrees as sw
import wakeup.wake_loop as wake_nucleo
from worktree import close as dw_cierre
from worktree import delivery as dw_entrega
from worktree import state as dw_nucleo
try:
    from worktree.close import retirar_no_finales  # símbolo que agrega el PR
except ImportError:
    retirar_no_finales = None

CABECERA = ("| Ticket | Lane | Depends on | State | Agent | Report | Updated |\n"
            "|---|---|---|---|---|---|---|\n")


class RestosFixture(fixtures.DevWorktreeFixture):
    """Helper de pedidos con recibo explícito; el git y la gestión son temporales."""

    def tablero(self, ticket):
        gestion = self.root.parent
        epic = gestion / "epic-restos"
        epic.mkdir(exist_ok=True)
        (epic / "STATUS.md").write_text(
            CABECERA + f"| {ticket} mapeo | dev | — | pending | — | — | 2026-11-01 |\n",
            encoding="utf-8")

    def pedido(self, pid, ticket, sit, *, con_commit=False):
        entry = {"id": pid, "project": str(self.project), "ticket": ticket,
                 "pm": "PM-test", "session": "ses-" + pid}
        entry.update(dw_entrega.prepare(str(self.root), entry))
        datos = {k: entry[k] for k in ("id", "project", "branch", "base", "gestion",
                                       "directory", "session", "ticket")}
        if con_commit:
            datos["commit"] = self.commit(entry)
        datos["status"] = sit
        dw_nucleo.receipt(str(self.root), pid).write_text(json.dumps(datos))
        with (self.root / ".lanzar" / "log").open("a") as f:
            f.write(json.dumps(entry) + "\n")
        self.harness_estado.estados[entry["session"]] = "inactiva"
        return entry

    def relanzar(self, ticket="T-1"):
        """D se lanza con `--retry`; el worktree y el recibo los crea el fixture."""
        rid = f"{ticket}--PM-test--D"
        entry = {"id": rid, "project": str(self.project), "ticket": ticket,
                 "pm": "PM-test", "session": "ses-" + rid, "retry": True}
        entry.update(dw_entrega.prepare(str(self.root), entry))
        self.harness_estado.estados[entry["session"]] = "inactiva"
        with (self.root / ".lanzar" / "log").open("a") as f:
            f.write(json.dumps(entry) + "\n")
        return rid, entry

    def recibos(self):
        return {pid: datos.get("status")
                for pid, datos, _ in dw_nucleo.recibos(str(self.root))}

    def estado_de(self, pid):
        from messaging import store as dw_estado
        return dw_estado.estado_recibo(str(self.root), pid)

    def ramas_dev(self):
        return self.git("branch", "--list", "dev/*", "--format=%(refname:short)").split()

    def conservadas(self):
        return self.git("branch", "--list", "conserva/*",
                        "--format=%(refname:short)").split()

    def archivos_de(self, rama):
        return self.git("ls-tree", "-r", "--name-only", rama)

    def candados(self, paths=None):
        out = self.git("worktree", "list", "--porcelain")
        actual, ruta = [], None
        for linea in out.splitlines():
            if linea.startswith("worktree "):
                ruta = str(Path(linea[len("worktree "):]).resolve())
            elif linea.startswith("locked"):
                actual.append(ruta)
        if paths is None:
            return len(actual)
        objetivos = {str(Path(p).resolve()) for p in paths}
        return sum(p in objetivos for p in actual)

    def vencido(self, entry, horas=48):
        gitdir = Path(self.git("rev-parse", "--absolute-git-dir", repo=entry["directory"]))
        antiguo = time.time() - horas * 3600
        for nombre in ("HEAD", "index", "logs/HEAD"):
            ruta = gitdir / nombre
            if ruta.exists():
                import os
                os.utime(ruta, (antiguo, antiguo))


@integracion
@lento('repo git temporal: lanzamientos, recibos y entregas reales')
class SupersederTest(RestosFixture, unittest.TestCase):
    def setUp(self):
        super().setUp()
        # El doble mínimo del fixture no ofrece `interrumpir`; el retiro de un
        # dev vivo usa el mismo puerto que `descartar --detener`.
        base = self.harness_estado

        class _Puerto(base.__class__):
            def interrumpir(self, sid):
                return False

        puerto = _Puerto()
        puerto.estados = base.estados
        cargador = type("Cargador", (), {"crear": lambda _self, _root: puerto})()
        parche = patch.object(harness, "cargar", return_value=cargador)
        parche.start()
        self.addCleanup(parche.stop)

    def test_intentos_previos_no_finales_quedan_superseded_al_entregar(self):
        a = self.pedido("T-1--PM-test--A", "T-1", "lanzado")
        b = self.pedido("T-1--PM-test--B", "T-1", "encolado")
        c = self.pedido("T-1--PM-test--C", "T-1", "delivered", con_commit=True)
        otro = self.pedido("T-2--PM-test--O", "T-2", "lanzado")
        ids = (a["id"], b["id"], c["id"])
        antes = [self.estado_de(pid) for pid in ids]
        self.assertEqual(antes, ["lanzado", "encolado", "entregado"], antes)

        rid, d = self.relanzar()
        sha = self.commit(d, "D")
        dw_entrega.deliver(str(self.root), rid, sha, d["directory"])

        sitios = self.recibos()
        for pid in ids:
            self.assertEqual(self.estado_de(pid), "superseded", (pid, sitios))
            self.assertEqual(sitios[pid], "superseded")
            self.assertEqual(json.loads(
                dw_nucleo.receipt(str(self.root), pid).read_text()).get("superseded_by"), rid)
        self.assertEqual(sitios[rid], "delivered")
        abiertos = [pid for pid, sit in sitios.items()
                    if sit not in dw_nucleo.FINAL and pid.startswith("T-1--")]
        self.assertEqual(len(abiertos), 1, (sitios, abiertos))
        self.assertEqual(sitios[otro["id"]], "lanzado")
        self.assertEqual(self.estado_de(otro["id"]), "lanzado")

    def test_relanzar_sin_entregar_no_supera_a_nadie(self):
        a = self.pedido("T-1--PM-test--A", "T-1", "lanzado")
        b = self.pedido("T-1--PM-test--B", "T-1", "encolado")
        antes = sum(s == "superseded" for s in self.recibos().values())
        rid, d = self.relanzar()
        dw_nucleo.receipt(str(self.root), rid).write_text(json.dumps({
            "id": rid, "project": str(self.project), "branch": d["branch"],
            "gestion": str(self.root.parent), "directory": d["directory"],
            "session": d["session"], "status": "lanzado"}))
        despues = sum(s == "superseded" for s in self.recibos().values())
        self.assertEqual((antes, despues), (0, 0))
        self.assertEqual(self.recibos()[a["id"]], "lanzado")
        self.assertEqual(self.recibos()[b["id"]], "encolado")


class TransicionTest(unittest.TestCase):
    def test_aristas_nuevas_y_rechazo_de_terminales(self):
        # RUST-25: no TABLA; open receipts project, terminal ones refuse.
        # Same strictness for these pairs, through the real projection.
        import tempfile
        from messaging import store as tienda
        with tempfile.TemporaryDirectory() as tmp:
            root = str(Path(tmp) / "inbox")
            os.makedirs(os.path.join(root, ".lanzar"))
            for sit in ("lanzado", "encolado", "bloqueado", "sin_entrega"):
                with self.subTest(sit=sit):
                    rid = f"T-9--PM-test--{sit}"
                    (Path(root) / ".lanzar" / (rid + ".delivery")).write_text(
                        json.dumps({"id": rid, "status": sit}), encoding="utf-8")
                    tienda.proyectar_recibo(root, rid, "superseded", superseded_by="T-9--PM-test--Z")
                    self.assertEqual(
                        json.loads((Path(root) / ".lanzar" / (rid + ".delivery")).read_text(encoding="utf-8"))["status"],
                        "superseded", f"arista {sit} → superseded no permitida: la agrega el PR")
            for sit in ("closed", "descartado"):
                with self.subTest(sit=sit):
                    rid = f"T-9--PM-test--{sit}"
                    (Path(root) / ".lanzar" / (rid + ".delivery")).write_text(
                        json.dumps({"id": rid, "status": sit}), encoding="utf-8")
                    with self.assertRaisesRegex(ValueError, "solo se actualizan recibos abiertos"):
                        tienda.proyectar_recibo(root, rid, "superseded", superseded_by="T-9--PM-test--Z")
            for sit in ("closed", "descartado"):
                with self.subTest(sit=sit):
                    rid = f"T-8--PM-test--{sit}"
                    (Path(root) / ".lanzar" / (rid + ".delivery")).write_text(
                        json.dumps({"id": rid, "status": sit}), encoding="utf-8")
                    with self.assertRaisesRegex(ValueError, "solo se actualizan"):
                        tienda.proyectar_recibo(root, rid, "superseded", superseded_by="T-8--PM-test--Z")


@integracion
@lento('repo git temporal: descartar pedidos encolados y lanzados')
class RetirarNoFinalesTest(RestosFixture, unittest.TestCase):
    def _preparar(self):
        self.tablero("T-1")
        encolados = [self.pedido(f"T-1--PM-test--E{i}", "T-1", "encolado")
                     for i in (1, 2)]
        lanzado = self.pedido("T-1--PM-test--L", "T-1", "lanzado")
        entrega = self.pedido("T-1--PM-test--D", "T-1", "delivered", con_commit=True)
        return encolados, lanzado, entrega

    def _marcar_y_contar(self, estado):
        self.assertIsNotNone(
            retirar_no_finales,
            "retirar_no_finales no existe: símbolo que agrega el PR",
        )
        encolados, lanzado, entrega = self._preparar()
        antes = self.recibos()
        self.assertEqual(sum(s not in dw_nucleo.FINAL for s in antes.values()), 4)
        salida = status.marcar(str(self.root.parent), "T-1", estado, nota="sin cupo")
        despues = self.recibos()
        ids = [e["id"] for e in encolados + [lanzado]]
        self.assertEqual(sum(s not in dw_nucleo.FINAL for s in despues.values()), 1)
        for pid in ids:
            recibo = json.loads(dw_nucleo.receipt(str(self.root), pid).read_text())
            self.assertEqual((recibo["status"], recibo["motivo"]), ("descartado", "sin cupo"), recibo)
        self.assertEqual(despues[entrega["id"]], "delivered")
        self.assertIn("conservado", salida)
        self.assertIn(entrega["id"], salida)
        # Idempotente: una segunda pasada no duplica ni reescribe la entrega.
        retirar_no_finales(str(self.root), "T-1", "sin cupo", str(self.database))
        self.assertEqual(self.recibos(), despues)
        return ids

    def test_dropped_retira_no_finales_y_conserva_la_entrega(self):
        ids = self._marcar_y_contar("dropped")
        self.assertEqual(self.recibos()[ids[0]], "descartado")

    def test_deferred_retira_no_finales_y_conserva_la_entrega(self):
        ids = self._marcar_y_contar("deferred")
        status.marcar(str(self.root.parent), "T-1", "deferred", nota="revisión")
        self.assertEqual(self.recibos()[ids[0]], "descartado")


@integracion
@lento('repo git temporal: reap con worktrees, ramas y candados reales')
class ReapRestosTest(RestosFixture, unittest.TestCase):
    def test_reap_retira_worktree_rama_y_candado_de_finales_y_del_sin_entrega_vencido(self):
        joven = self.pedido("T-1--PM-test--J", "T-1", "sin_entrega")
        entrega = self.pedido("T-1--PM-test--D", "T-1", "delivered", con_commit=True)
        retirados = []
        for nombre, sit in (("S", "superseded"), ("X", "descartado"), ("V", "sin_entrega")):
            entry = self.pedido(f"T-1--PM-test--{nombre}", "T-1", sit)
            self.vencido(entry)
            retirados.append(entry)
        # Trabajo sin commitear de uno de los retirados: se conserva en conserva/wt-*.
        work = Path(retirados[0]["directory"]) / "trabajo.txt"
        work.write_text("sin commitear\n")

        antes_wt = len(sw.worktrees(str(self.project)))
        antes_ramas = self.ramas_dev()
        antes_candados = self.candados()
        self.assertEqual((antes_wt, len(antes_ramas), antes_candados), (5, 5, 5))

        ahora = time.time()  # reloj inyectado: los viejos llevan 48 h de mtime
        lineas = sw.reap(str(self.project), "main", set(), older=24, now=ahora)

        despues_wt = len(sw.worktrees(str(self.project)))
        despues_ramas = self.ramas_dev()
        self.assertEqual((antes_wt, despues_wt), (5, 2))
        self.assertEqual((len(antes_ramas), len(despues_ramas)), (5, 2))
        self.assertEqual((antes_candados, self.candados()), (5, 2))
        por_nombre = {Path(p).name for p in sw.worktrees(str(self.project))}
        self.assertEqual(por_nombre, {Path(joven["directory"]).name,
                                      Path(entrega["directory"]).name})
        self.assertTrue(any("conserva/wt-" in l for l in lineas), lineas)
        conservadas = self.conservadas()
        self.assertTrue(conservadas, lineas)
        self.assertIn("trabajo.txt", self.archivos_de(conservadas[0]))

    def test_reap_poda_entradas_locked_sin_directorio_y_no_toca_las_vivas(self):
        muertos = [self.pedido(f"T-1--PM-test--M{i}", "T-1", "delivered", con_commit=True)
                   for i in (1, 2, 3)]
        for entry in muertos:
            self.vencido(entry)
            shutil.rmtree(entry["directory"])
        vivo = self.pedido("T-1--PM-test--V", "T-1", "lanzado")
        self.vencido(vivo)
        self.assertEqual(len(sw.worktrees(str(self.project))), 4)
        self.assertEqual(self.candados(), 4)

        ahora = time.time()  # reloj inyectado: los viejos llevan 48 h de mtime
        lineas = sw.reap(str(self.project), "main", set(), older=24, now=ahora)

        self.assertEqual(len(sw.worktrees(str(self.project))), 1)
        self.assertEqual(self.candados([vivo["directory"]]), 1)
        pruned = [l for l in lineas if l.startswith("pruned ")]
        self.assertEqual(len(pruned), 3, lineas)
        for entry in muertos:
            self.assertTrue(any(entry["directory"] in l for l in pruned), (entry, lineas))


class EngancheTest(unittest.TestCase):
    def test_el_barrido_llama_al_reap_una_vez(self):
        import tempfile
        with tempfile.TemporaryDirectory() as tmp, \
             patch.object(sw, "reap", return_value=[]) as reap, \
             patch.object(sw, "in_use", return_value=set()):
            wake_nucleo.ciclo_incremental(tmp, tmp, lambda: None, lambda *_a: (set(), 0))
        self.assertEqual(reap.call_count, 1)
        self.assertEqual(reap.call_args.args[0], tmp)


if __name__ == "__main__":
    unittest.main()
