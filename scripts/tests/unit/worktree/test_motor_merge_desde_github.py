"""MOTOR-MERGE-DESDE-GITHUB · el «/merge» del dueño en GitHub mergea con gate.

Candados con `gh` falso y sin red: con `/merge` válido y atado al head, el
motor encarga al PO la firma por el escritor único (`dev_worktree aprobar`,
sobre el head y con la URL del comentario en la nota) y, cuando la firma está,
`close.mergear` se llama una sola vez con `head=F` (el head revisado cuya
fusión F se gatea y se empuja). Sin `/merge` válido, ni encargo ni merge ni
comentario. Todo pasa por `motor.avanzar`, la cadencia que ya existe.
"""
from __future__ import annotations

import contextlib
import json
import unittest
from datetime import datetime, timezone
from unittest.mock import patch

import messaging.mailbox as inbox  # noqa: E402
import messaging.routing as ruteo  # noqa: E402
import worktree.engine as motor  # noqa: E402
import worktree.pr_watch as pr_watch  # noqa: E402
from worktree import close as cierre  # noqa: E402
from worktree import register as registro  # noqa: E402
from worktree import state as nucleo  # noqa: E402
from unit.cli.test_motor_pr_por_pedido import _MotorFixture  # noqa: E402
from unit.worktree.test_motor_registrar import HEAD, PID, SHA, TREE  # noqa: E402

PR = 17
DUEÑO = "owner"  # login del `owner` de `owner/app`
COMITE_EN = "2026-12-03T10:00:00Z"
MERGE_EN = "2026-12-03T10:05:00Z"
URL = f"https://github.com/owner/app/pull/{PR}#issuecomment-1"
OTRO_HEAD = "f" * 40


def _comentario(body="/merge", login=DUEÑO, creado=MERGE_EN, url=URL):
    return {"body": body, "author": {"login": login}, "createdAt": creado, "url": url}


def _commit(oid=HEAD, fecha=COMITE_EN):
    return {"oid": oid, "committedDate": fecha}


class MergeDesdeGithubTest(_MotorFixture, unittest.TestCase):
    def setUp(self):
        super().setUp()
        self.comentarios_vistos = []
        self.commits_vistos = [_commit()]
        self.gh_calls = []
        self.merge_calls = []
        self.comentarios = []
        self.encargos = []

    def _recibo(self, comentarios, **campos):
        self.entry.pop("linea", None)  # PR por pedido: sin regla de línea
        self.entry["branch"] = f"dev/{PID}"
        datos = {k: self.entry[k] for k in
                 ("id", "project", "branch", "base", "gestion", "directory", "session")}
        datos.update(id=PID, status="delivered", commit=SHA, ticket="T-1",
                     pm="PM-test", pr=PR, pr_head=HEAD,
                     pr_repo="owner/app", pr_branch=f"dev/{PID}",
                     pr_title="T-1", **campos)
        inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)
        self.comentarios_vistos = comentarios

    def _fila_gate(self):
        """Gate vigente sobre el head: en la base ninguna regla del motor calza."""
        fila = {"inicio": datetime.now().astimezone().isoformat(timespec="seconds"),
                "proyecto": "app", "ticket": "T-1", "pr": PR, "sha": HEAD,
                "tree": TREE, "resultado": "ok",
                "tests": {"corridos": 3, "fallidos": 0}}
        ruta = self.gestion / ".sesiones" / "gates.jsonl"
        with ruta.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila) + "\n")

    def _firmar(self, head=HEAD, url=URL):
        """Firma que el PO escribe con el escritor existente, sobre el head."""
        fila = {"pr": PR, "sha": head, "por": "po",
                "nota": f"comentario /merge del dueño en GitHub: {url}",
                "fecha": datetime.now(timezone.utc).isoformat(timespec="seconds")}
        ruta = self.gestion / ".sesiones" / "aprobaciones.jsonl"
        with ruta.open("a", encoding="utf-8") as f:
            f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def _gh(self, repo, *args):
        self.gh_calls.append(args)
        if args[:2] == ("repo", "view"):
            return "owner/app\n"
        if args[:2] == ("pr", "view"):
            campo = args[args.index("--json") + 1] if "--json" in args else ""
            if campo == "comments,commits":
                return json.dumps({"comments": self.comentarios_vistos,
                                   "commits": self.commits_vistos})
            return json.dumps({"state": "OPEN", "mergeCommit": None,
                               "headRefOid": HEAD, "headRefName": f"dev/{PID}",
                               "headRepositoryOwner": {"login": DUEÑO},
                               "title": "T-1"})
        if args[:2] == ("pr", "comment"):
            self.comentarios.append(args)
            return ""
        if args[:1] == ("api",):
            return json.dumps({"number": PR, "state": "open",
                               "base": {"ref": "main", "repo": {"full_name": "owner/app"}},
                               "head": {"ref": f"dev/{PID}", "sha": HEAD,
                                        "repo": {"full_name": "owner/app"}},
                               "html_url": f"https://github.com/owner/app/pull/{PR}"})
        raise AssertionError(f"gh inesperado: {args!r}")

    def _enviar(self, root, clase, remitente, texto, **kw):
        self.encargos.append((clase, texto))
        return "M-1"

    def _mergear(self, root, pedido, pr, db_path, *, head=None, merge_auto=False, **kw):
        self.merge_calls.append((pedido, pr, head, merge_auto))
        # `mergear` cierra el recibo: una sola llamada por pasada sobre el mismo F.
        ruta = nucleo.receipt(root, pedido)
        datos = json.loads(ruta.read_text())
        datos["status"] = "closed"
        inbox.write_request(str(ruta), datos)
        return {"estado": "ok"}

    def _registrar(self, root, pedido, pr, sha, *, via_linea=False):
        raise AssertionError("con /merge del dueño no se re-registra la PR")

    @contextlib.contextmanager
    def _motor(self, mergear=None, registrar=None):
        with patch.object(pr_watch, "_gh", side_effect=self._gh), \
             patch.object(pr_watch, "pull_identity",
                          side_effect=lambda repo, number, **kw: {
                              "pr_head": self._leer()["pr_head"]}), \
             patch.object(ruteo, "enviar", side_effect=self._enviar), \
             patch.object(cierre, "mergear",
                          side_effect=mergear or self._mergear), \
             patch.object(registro, "register_pr",
                          side_effect=registrar or self._registrar):
            yield

    def _sin_espera(self):
        """Vence la ventana de la espera sin `sleep`: estado quieto de la pasada."""
        ruta = nucleo.receipt(self.root, PID)
        datos = json.loads(ruta.read_text())
        datos.pop("espera", None)
        datos.pop("excepcion", None)
        inbox.write_request(str(ruta), datos)

    def _lector_unico(self):
        return any(a[:2] == ("pr", "view") and "comments,commits" in a
                   for a in self.gh_calls)

    def _pedidos_firma(self):
        return [m for m in self.encargos if m[0] == "decision" and "[encargo]" in m[1]]

    def _comando(self):
        pedidos = self._pedidos_firma()
        self.assertEqual(len(pedidos), 1, pedidos)
        clase, texto = pedidos[0]
        self.assertEqual(clase, "decision")
        self.assertIn("[encargo]", texto)
        self.assertIn("dev_worktree aprobar", texto)
        return texto

    def test_merge_valido_pide_firma_y_mergea_una_vez_sobre_f(self):
        self._recibo([_comentario()])
        self._fila_gate()
        with self._motor():
            # Sin firma no se mergea: el encargo pide la del PO por el escritor
            # existente, sobre el head y con la URL del comentario en la nota.
            self.assertTrue(motor.avanzar(self.root))
            texto = self._comando()
            self.assertIn(f"--sha {HEAD}", texto)
            self.assertIn("--pr " + str(PR), texto)
            self.assertIn(URL, texto)
            self.assertEqual(self.merge_calls, [])
            self.assertFalse(motor.avanzar(self.root))  # espera de firma
            self.assertEqual(len(self._pedidos_firma()), 1)
            self._sin_espera()
            self._firmar()
            self.assertTrue(motor.avanzar(self.root))
            self.assertFalse(motor.avanzar(self.root))
        # `head=F`: el motor entrega el head revisado; `mergear` gatea y empuja F.
        self.assertEqual(self.merge_calls, [(PID, PR, HEAD, True)])
        self.assertTrue(self._lector_unico())
        self.assertEqual(self.comentarios, [])
        self.assertEqual(self._leer()["status"], "closed")

    def test_merge_de_otro_login_no_dispara(self):
        self._recibo([_comentario(login="otro")])
        self._fila_gate()
        with self._motor():
            self.assertFalse(motor.avanzar(self.root))
        # El motor consultó comments,commits: en la base esa lectura no existe
        # (falla aquí, con aserción, no con error de import ni de red).
        self.assertTrue(self._lector_unico(), self.gh_calls)
        self.assertEqual(self._pedidos_firma(), [])
        self.assertEqual(self.merge_calls, [])
        self.assertEqual(self.comentarios, [])

    def test_merge_anterior_al_ultimo_commit_no_dispara(self):
        self._recibo([_comentario(creado="2026-12-03T09:00:00Z")])
        self._fila_gate()
        with self._motor():
            self.assertFalse(motor.avanzar(self.root))
        self.assertTrue(self._lector_unico(), self.gh_calls)
        self.assertEqual(self._pedidos_firma(), [])
        self.assertEqual(self.merge_calls, [])

    def test_texto_parecido_no_dispara(self):
        for cuerpo in ("/merge por favor", "/merge2", "/MERGE", "merge", "/merge."):
            with self.subTest(cuerpo=cuerpo):
                self._recibo([_comentario(body=cuerpo)])
                self._fila_gate()
                with self._motor():
                    self.assertFalse(motor.avanzar(self.root))
                self.assertEqual(self._pedidos_firma(), [])
                self.assertEqual(self.merge_calls, [])
                self.assertEqual(self.comentarios, [])

    def test_rojo_deja_un_comentario_por_head(self):
        self._recibo([_comentario()])
        self._fila_gate()
        self._firmar()

        def rojo(root, pedido, pr, db_path, *, head=None, **kw):
            self.merge_calls.append((pedido, pr, head, kw.get("merge_auto")))
            raise ValueError("gate rojo: test_x falló")

        with self._motor(mergear=rojo, registrar=lambda *a, **k: None):
            self.assertTrue(motor.avanzar(self.root))
            self.assertEqual(len(self.comentarios), 1)
            self.assertIn("🔴", self.comentarios[0][-1])
            self.assertIn("test_x", self.comentarios[0][-1])
            self.assertNotIn("merged_at", self._leer())
            # Misma señal y mismo head en otra pasada: no se comenta dos veces.
            self._sin_espera()
            self.assertTrue(motor.avanzar(self.root))
            self.assertEqual(len(self.comentarios), 1)
            # Push posterior: el /merge viejo ya no calza; hace falta otro.
            self.commits_vistos = [_commit(oid=OTRO_HEAD,
                                           fecha="2026-12-03T11:00:00Z")]
            datos = self._leer()
            datos["pr_head"] = OTRO_HEAD
            inbox.write_request(str(nucleo.receipt(self.root, PID)), datos)
            self._sin_espera()
            self.assertTrue(motor.avanzar(self.root))
            self.assertEqual(len(self.comentarios), 1)
            self.comentarios_vistos = [_comentario(creado="2026-12-03T11:05:00Z")]
            self._firmar(head=OTRO_HEAD)
            self._sin_espera()
            self.assertTrue(motor.avanzar(self.root))
            self.assertEqual(len(self.comentarios), 2)
        self.assertEqual(len(self.merge_calls), 3)
        self.assertEqual([c[2] for c in self.merge_calls], [HEAD, HEAD, OTRO_HEAD])
        # Las firmas ya están registradas sobre ambos heads: no se piden de nuevo.
        self.assertEqual(self._pedidos_firma(), [], self.encargos)
        self.assertNotIn("merged_at", self._leer())


if __name__ == "__main__":
    unittest.main()
