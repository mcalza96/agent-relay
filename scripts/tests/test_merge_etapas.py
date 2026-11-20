"""Candados MERGE-ETAPAS (dueño M-805, vía claude): mergear pre-chequea la fusión
con `git merge-tree` antes del rojo-sin-fix y cada etapa deja su fila en gates.jsonl.

- PR con conflicto: rechazo en segundos sin correr la suite del rojo (la previa
  detecta el conflicto; antes el rojo corría la suite completa primero).
- PR limpio atrasado: mismo flujo y veredicto que hoy, más una fila por etapa
  (previa-fusion, rojo-sin-fix, fusionado) y el total atribuido de mergear.
- M-132 (dueño vía claude M-892): el total trae `resultado` (ok|conflicto|rojo|
  error) + `motivo` cuando no completa, en un solo try/finally de `_merge_pr`.
  Head cambiado y cola en curso se rechazan antes de `_cola`/`_al_dia` sin dejar
  fila; la señal del tope externo (SIGALRM/SIGTERM) deja motivo tope y retira
  la rama de cola.
"""
import json
import os
import signal
import sys
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from test_dev_worktree import DevWorktreeFixture  # noqa: E402
import dev_worktree as dw  # noqa: E402


class MergeEtapasTest(DevWorktreeFixture, unittest.TestCase):
    def setUp(self):
        super().setUp()
        self._aislar = patch.dict(
            os.environ,
            {"VERIFICAR_COMMIT_LOCK_DIR": str(self.base / "candado"),
             "CORRIDAS": str(self.base / "corridas.log")})
        self._aislar.start()
        self.addCleanup(self._aislar.stop)
        self.sesiones = self.root.parent / ".sesiones"

    def filas(self):
        path = self.sesiones / "gates.jsonl"
        if not path.is_file():
            return []
        return [json.loads(linea) for linea in path.read_text().splitlines()
                if linea.strip()]

    def corridas(self):
        log = self.base / "corridas.log"
        return log.read_text().splitlines() if log.is_file() else []

    def gate_suite(self, espera=0):
        """Gate realista: corre sobre el árbol y tarda `espera` segundos."""
        with open(self.project / ".scrum.toml", "a", encoding="utf-8") as f:
            f.write('gate = \'git rev-parse HEAD >> "$CORRIDAS"; '
                    f'sleep {espera}; test "$(cat resultado.txt)" = "entrega"\'\n')

    def mergea_con_rama_en_origin(self, entry, head):
        self.git("push", "-q", "origin", entry["branch"])
        self.pr_sha = head
        merges = []

        def gh_extra(*args):
            if args[:2] == ("pr", "merge"):
                self.git("merge", "-q", "--ff-only", args[-1])
                merges.append(args)
                return ""
            return json.dumps({"state": "MERGED" if merges else "OPEN",
                               "mergeCommit": {"oid": self.git("rev-parse", "main")}
                               if merges else None})
        self.gh_extra = gh_extra
        with patch.object(dw, "sync_main"):
            return dw.mergear(str(self.root), entry["id"], None, str(self.database)), merges

    def test_conflicto_rechaza_rapido_sin_correr_el_rojo(self):
        """Candado rojo: con conflicto, mergear rechaza en segundos sin gastar
        la suite del rojo (antes corría la suite completa primero)."""
        self.gate_suite(espera=8)
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        self.assertEqual(len(self.corridas()), 1)  # registrar-pr gateó el head
        (self.project / "resultado.txt").write_text("main\n")
        self.git("add", "resultado.txt")
        self.git("commit", "-qm", "main toca lo mismo")
        self.git("push", "-q", "origin", "main")
        main_antes = self.git("rev-parse", "main")
        self.git("push", "-q", "origin", e["branch"])
        self.pr_sha = sha
        merges = []
        self.gh_extra = lambda *args: (merges.append(args), "")[1] if args[:2] == ("pr", "merge") \
            else json.dumps({"state": "MERGED" if merges else "OPEN",
                             "mergeCommit": {"oid": self.git("rev-parse", "main")} if merges else None})
        base = self.git("merge-base", main_antes, sha)
        # Lo que gastaba el orden viejo: el rojo corre la suite completa.
        t0 = time.monotonic()
        dw._rojo_sin_fix(str(self.project), base, sha)
        t_rojo = time.monotonic() - t0
        self.assertEqual(len(self.corridas()), 2)
        self.assertGreaterEqual(t_rojo, 8)
        # El orden nuevo: la previa detecta el conflicto sin correr suites.
        with patch.object(dw, "sync_main"):
            t0 = time.monotonic()
            with self.assertRaisesRegex(ValueError, "conflictos de texto") as ctx:
                dw.mergear(str(self.root), e["id"], None, str(self.database))
            t_merge = time.monotonic() - t0
        self.assertIn("reubicar", str(ctx.exception))
        self.assertIn("linea sincronizar", str(ctx.exception))
        self.assertLess(t_merge, 5)
        self.assertLess(t_merge, t_rojo)
        self.assertEqual(len(self.corridas()), 2)  # el rojo no volvió a correr
        print(f"[merge-etapas] rojo-orden-viejo={t_rojo:.2f}s "
              f"mergear-con-previa={t_merge:.2f}s corridas={len(self.corridas())}")
        self.assertEqual(merges, [])
        self.assertEqual(self.git("rev-parse", "main"), main_antes)
        self.assertEqual(self.git("rev-parse", e["branch"]), sha)
        self.assertEqual(self.git("branch", "--list", "scrum-cola-*"), "")
        previas = [f for f in self.filas() if f.get("etapa") == "previa-fusion"]
        self.assertEqual(len(previas), 1)
        self.assertEqual(previas[0]["resultado"], "conflicto")
        self.assertEqual(previas[0]["archivos"], ["resultado.txt"])
        self.assertLess(previas[0]["duracion_s"], 5)
        self.assertEqual(previas[0]["pr"], 1)
        # M-129: el rechazo temprano deja resultado + motivo sin gastar suite,
        # y el total cuenta lo quemado con su motivo.
        self.assertEqual(previas[0]["motivo"], "conflicto")
        totales = [f for f in self.filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(totales), 1)
        self.assertEqual((totales[0]["resultado"], totales[0]["motivo"]),
                         ("conflicto", "conflicto"))
        self.assertEqual(set(totales[0]["etapas"]), {"previa_s"})
        self.assertEqual((totales[0]["ticket"], totales[0]["pr"]), ("T-1", 1))

    def test_limpio_deja_fila_por_etapa_mas_total(self):
        """Candado verde: PR limpio atrasado entra igual que hoy, más una fila
        por etapa (previa, rojo, fusionado) y el total atribuido."""
        self.gate_suite()
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        (self.project / "ajeno.txt").write_text("ajeno\n")
        self.git("add", "ajeno.txt")
        self.git("commit", "-qm", "main avanza sin conflicto")
        self.git("push", "-q", "origin", "main")
        result, merges = self.mergea_con_rama_en_origin(e, sha)
        self.assertEqual(result["status"], "closed")
        self.assertEqual(len(merges), 1)
        empujado = self.git("rev-parse", "main")
        self.assertNotEqual(empujado, sha)
        self.assertEqual(self.corridas(), [sha, sha, empujado])
        filas = self.filas()
        self.assertEqual(len(filas), 5)
        registro, previa, rojo, fusionado, total = filas
        self.assertNotIn("etapa", registro)  # registrar-pr: fila de siempre
        self.assertEqual(registro["resultado"], "ok")
        self.assertEqual((previa["etapa"], previa["resultado"]), ("previa-fusion", "limpia"))
        self.assertLess(previa["duracion_s"], 5)
        self.assertEqual((rojo["etapa"], rojo["resultado"]), ("rojo-sin-fix", "rojo"))
        self.assertEqual((fusionado["etapa"], fusionado["resultado"]), ("fusionado", "ok"))
        self.assertEqual((total["etapa"], total["resultado"]), ("mergear-total", "ok"))
        self.assertNotIn("duracion_s", total)  # el total no es corrida: no mueve el p90
        self.assertEqual(total["resultado"], "ok")
        self.assertNotIn("motivo", total)  # M-132: el flujo limpio no trae motivo
        self.assertNotIn("motivo", previa)
        self.assertEqual(set(total["etapas"]), {"previa_s", "rojo_s", "fusionado_s"})
        self.assertEqual(total["total_s"], round(sum(total["etapas"].values()), 2))
        for fila in (previa, rojo, fusionado, total):
            self.assertEqual((fila["ticket"], fila["pr"]), ("T-1", 1))
        print(f"[merge-etapas] total={json.dumps(total, sort_keys=True)}")

    def test_head_cambiado_rechaza_sin_dejar_fila(self):
        """M-132 (mecanismo 24): si el head cambió tras la revisión, mergear no
        mergea nada y se rechaza antes de `_cola`/`_al_dia`, sin dejar fila
        total ni gastar suite."""
        self.gate_suite()
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        self.assertEqual(len(self.corridas()), 1)  # registrar-pr gateó el head
        self.pr_sha = "0" * 40  # alguien empujó otro head tras la revisión
        merges = []
        self.gh_extra = lambda *args: json.dumps({"state": "OPEN", "mergeCommit": None}) \
            if args[:2] == ("pr", "view") else (_ for _ in ()).throw(AssertionError(args))
        with patch.object(dw, "sync_main"):
            with self.assertRaisesRegex(ValueError, "head del PR cambió"):
                dw.mergear(str(self.root), e["id"], None, str(self.database))
        self.assertEqual(merges, [])
        self.assertEqual(len(self.corridas()), 1)  # sin suite gastada
        totales = [f for f in self.filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(totales, [])  # rechazo previo: sin fila
        previas = [f for f in self.filas() if f.get("etapa") == "previa-fusion"]
        self.assertEqual(previas, [])

    def test_cola_en_curso_rechaza_sin_dejar_fila(self):
        """M-132 (mecanismo 25): con otra cola a medio camino, mergear rechaza
        igual que hoy antes de `_cola`/`_al_dia`, sin dejar fila total ni gastar
        suites (la guarda corre antes de la previa y el rojo)."""
        self.gate_suite()
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        (self.project / "ajeno.txt").write_text("ajeno\n")
        self.git("add", "ajeno.txt")
        self.git("commit", "-qm", "main avanza sin conflicto")
        self.git("push", "-q", "origin", "main")
        self.git("push", "-q", "origin", e["branch"])
        self.pr_sha = sha
        tmp = f"scrum-cola-1-{sha[:12]}"
        self.git("branch", tmp, sha)  # otra cola a medio camino
        merges = []
        self.gh_extra = lambda *args: (merges.append(args), "")[1] if args[:2] == ("pr", "merge") \
            else json.dumps({"state": "MERGED" if merges else "OPEN",
                             "mergeCommit": {"oid": self.git("rev-parse", "main")} if merges else None})
        with patch.object(dw, "sync_main"):
            with self.assertRaisesRegex(ValueError, "cola en curso"):
                dw.mergear(str(self.root), e["id"], None, str(self.database))
        self.assertEqual(merges, [])
        self.assertEqual(len(self.corridas()), 1)  # registrar-pr: previa y rojo no corrieron
        totales = [f for f in self.filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(totales, [])  # rechazo previo: sin fila
        previas = [f for f in self.filas() if f.get("etapa") == "previa-fusion"]
        self.assertEqual(previas, [])
        self.git("branch", "-D", tmp)  # higiene del fixture

    def test_tope_deja_total_con_motivo(self):
        """M-132 (mecanismo 26): si el gate se corta por el tope, mergear no
        completa y el total deja resultado error con motivo tope (simulado,
        sin quemar minutos)."""
        self.gate_suite()
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        self.assertEqual(len(self.corridas()), 1)
        self.pr_sha = sha
        self.gh_extra = lambda *args: json.dumps({"state": "OPEN", "mergeCommit": None}) \
            if args[:2] == ("pr", "view") else (_ for _ in ()).throw(AssertionError(args))
        with patch.object(dw, "sync_main"), \
                patch.object(dw, "gate", side_effect=dw.TopeExcedido("gate excedio el tope de 900 s")):
            with self.assertRaisesRegex(ValueError, "tope"):
                dw.mergear(str(self.root), e["id"], None, str(self.database))
        self.assertEqual(len(self.corridas()), 1)  # el tope simulado no corre suite
        totales = [f for f in self.filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(totales), 1)
        total = totales[0]
        self.assertEqual((total["resultado"], total["motivo"]), ("error", "tope"))
        self.assertEqual(set(total["etapas"]), {"previa_s", "fusionado_s"})
        self.assertEqual((total["ticket"], total["pr"]), ("T-1", 1))

    def test_senal_a_mitad_de_cola_deja_tope_y_retira_la_rama(self):
        """M-132/M-137 (caso real claude M-905, PR 125): el tope externo mata
        mergear a mitad de cola con SIGTERM (la alarma perl usa SIGALRM,
        rc=142). El manejador lo convierte en TopeExcedido: el finally único
        deja el total con motivo tope y `_cola` retira la rama scrum-cola-*."""
        self.gate_suite()
        e = self.launch()
        sha = self.commit(e)
        self.deliver(e, sha)
        (self.project / "ajeno.txt").write_text("ajeno\n")
        self.git("add", "ajeno.txt")
        self.git("commit", "-qm", "main avanza sin conflicto")
        self.git("push", "-q", "origin", "main")
        self.git("push", "-q", "origin", e["branch"])
        self.pr_sha = sha
        merges = []
        self.gh_extra = lambda *args: (merges.append(args), "")[1] if args[:2] == ("pr", "merge") \
            else json.dumps({"state": "OPEN", "mergeCommit": None})

        def gate_suicida(*args, **kwargs):
            os.kill(os.getpid(), signal.SIGTERM)  # el tope externo llega aquí
            time.sleep(30)
            return sha

        with patch.object(dw, "sync_main"), \
                patch.object(dw, "gate", side_effect=gate_suicida):
            with self.assertRaisesRegex(ValueError, "tope"):
                dw.mergear(str(self.root), e["id"], None, str(self.database))
        self.assertEqual(merges, [])  # no se empujó ni se mergeó nada
        self.assertEqual(self.git("rev-parse", "main"), self.git("rev-parse", "origin/main"))
        self.assertEqual(self.git("branch", "--list", "scrum-cola-*"), "")
        totales = [f for f in self.filas() if f.get("etapa") == "mergear-total"]
        self.assertEqual(len(totales), 1)
        total = totales[0]
        self.assertEqual((total["resultado"], total["motivo"]), ("error", "tope"))
        self.assertEqual(set(total["etapas"]), {"previa_s", "rojo_s", "fusionado_s"})
        self.assertEqual((total["ticket"], total["pr"]), ("T-1", 1))
        print(f"[merge-etapas] total-senal={json.dumps(total, sort_keys=True)}")


if __name__ == "__main__":
    unittest.main()
