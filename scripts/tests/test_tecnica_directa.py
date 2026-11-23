"""TECNICA-DIRECTA · aviso a quien firma, merges en serie y doc sin resincronización manual.

Todo con dobles (protocolo-tests M-49): `inbox.send`,
`pr_watch._already_delivered`, `dw_cierre._entry`, `dw_cierre._merge_pr`,
`dw_cierre.close` y `dw_cierre._cerrar_fila_tablero` son falsos; reales son
`_avisar_pr_al_po`, `politica`, `_ui_de_pr`, `mergear` (cuerpo entero bajo el lock)
y el texto de SKILL.md.
"""
import concurrent.futures
import json
import os
import re
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from dw import cierre as dw_cierre  # noqa: E402
from dw import nucleo as dw_nucleo  # noqa: E402
from dw import registro as dw_registro  # noqa: E402
import inbox  # noqa: E402
import pr_watch  # noqa: E402

REPO = Path(__file__).resolve().parents[2]
PR_SIN_UI = 11
PR_UI = 12


class TecnicaDirectaTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.gestion = base / "gestion"
        self.gestion.mkdir()
        self.root = self.gestion / "inbox"
        (self.root / ".lanzar").mkdir(parents=True)
        (self.root / ".lineas").mkdir(parents=True)
        self.project = base / "app"
        self.project.mkdir()
        (self.project / ".scrum.toml").write_text(
            f'gestion = "{self.gestion}"\n'
            'gate = "python3 -m unittest discover -s scripts/tests"\n'
            'merge_autoriza = ["po", "tecnica"]\n', encoding="utf-8")
        self.sha = "a" * 40

    def _pid(self, pr):
        return f"TD--PM-x--{pr:03d}"

    def _entry(self, pr):
        return {"id": self._pid(pr), "project": str(self.project),
                "branch": f"dev/{self._pid(pr)}", "base": "0" * 40,
                "gestion": str(self.gestion), "directory": "/wt",
                "session": f"ses-{pr}", "ticket": "TD-1", "pm": "PM-x"}

    def _recibo(self, pr, *, preview="__ausente__"):
        datos = dict(self._entry(pr), status="delivered", commit="c" * 40,
                     pr=pr, pr_head=self.sha, rojo={"head": self.sha})
        if preview != "__ausente__":
            datos["preview"] = preview
        inbox.write_request(str(dw_nucleo.receipt(str(self.root), self._pid(pr))), datos)
        return datos

    def _data(self, pr):
        return {"pr_repo": "owner/app", "pr": pr, "pr_head": self.sha}

    def _avisar(self, pr, entregado=False):
        vistos = []
        with patch.object(pr_watch, "_already_delivered", return_value=entregado), \
                patch.object(inbox, "send",
                             side_effect=lambda r, to, s, x: vistos.append((to, x)) or f"M-{len(vistos)}"):
            mid = dw_registro._avisar_pr_al_po(str(self.root), self._entry(pr), self._data(pr))
        return mid, vistos

    @staticmethod
    def _etiqueta(texto):
        m = inbox.ETIQUETA_RE.match(texto)
        assert m is not None, f"sin etiqueta: {texto[:60]}"
        assert m.group(1) in inbox.ETIQUETAS, f"etiqueta no permitida por send: {m.group(1)}"
        return m.group(1)

    def test_sin_ui_encargo_a_tecnica_y_po_solo_informativo(self):
        self._recibo(PR_SIN_UI, preview=None)  # --sin-preview: clave presente en null
        mid, vistos = self._avisar(PR_SIN_UI)
        self.assertIsNotNone(mid)
        encargos = [(to, x) for to, x in vistos if self._etiqueta(x) == "encargo"]
        self.assertEqual([to for to, _ in encargos], ["claude"])
        po = [x for to, x in vistos if to == "PO"]
        self.assertEqual(len(po), 1)
        self.assertNotEqual(self._etiqueta(po[0]), "encargo")
        token = f"[pr:owner/app#{PR_SIN_UI}@{self.sha}]"
        self.assertIn(token, encargos[0][1])
        self.assertIn(token, po[0])
        # Idempotente: ya entregado no reavisa a nadie.
        mid2, vistos2 = self._avisar(PR_SIN_UI, entregado=True)
        self.assertIsNone(mid2)
        self.assertEqual(vistos2, [])

    def test_con_ui_encargo_a_po_y_tecnica(self):
        self._recibo(PR_UI, preview={"pid": 1, "port": 3000, "sha": self.sha})
        mid, vistos = self._avisar(PR_UI)
        self.assertIsNotNone(mid)
        encargos = [(to, x) for to, x in vistos if self._etiqueta(x) == "encargo"]
        self.assertEqual(sorted(to for to, _ in encargos), ["PO", "claude"])
        self.assertFalse(any(to == "PO" and self._etiqueta(x) != "encargo" for to, x in vistos))

    def test_sin_dato_ui_fail_closed_a_todas_las_firmas(self):
        # Sin entrega registrada con ese PR: _ui_de_pr es None y el encargo va
        # a todas las firmas de merge_autoriza.
        mid, vistos = self._avisar(99)
        self.assertIsNotNone(mid)
        encargos = sorted(to for to, x in vistos if self._etiqueta(x) == "encargo")
        self.assertEqual(encargos, ["PO", "claude"])

    def test_dos_mergear_concurrentes_se_serializan(self):
        prs = [21, 22]
        for pr in prs:
            self._recibo(pr, preview=None)
        entradas = {self._pid(pr): self._entry(pr) for pr in prs}
        eventos = []
        sha_por_pr = {pr: ("d" if pr == 21 else "e") * 40 for pr in prs}

        def merge_falso(project, number, head, *args, **kwargs):
            eventos.append((number, "entra", time.monotonic()))
            time.sleep(0.6)
            eventos.append((number, "sale", time.monotonic()))
            return sha_por_pr[number]

        def correr(pr):
            return dw_cierre.mergear(str(self.root), self._pid(pr), None, ":memory:",
                                     head=self.sha, merge_auto=True)

        with patch.object(dw_cierre, "_entry", side_effect=lambda r, i: entradas[i]), \
                patch.object(dw_cierre, "_merge_pr", side_effect=merge_falso), \
                patch.object(dw_cierre, "close", return_value={"status": "closed"}), \
                patch.object(dw_cierre, "_cerrar_fila_tablero", return_value=None), \
                patch.object(inbox, "send", return_value="M-1"):
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                futuros = [pool.submit(correr, pr) for pr in prs]
                resultados = [f.result(timeout=60) for f in futuros]  # tope de tiempo
        self.assertTrue(all(r.get("status") == "closed" for r in resultados))
        marca = {}
        for number, tipo, cuando in eventos:
            marca.setdefault(number, {})[tipo] = cuando
        self.assertEqual(sorted(marca), prs)
        primero, segundo = (prs if marca[prs[0]]["entra"] <= marca[prs[1]]["entra"] else prs[::-1])
        self.assertGreaterEqual(marca[segundo]["entra"], marca[primero]["sale"])

    def test_sin_literales_de_buzon_en_registro_y_cierre(self):
        patron = re.compile(r"""["'](?:PO|claude)["']""")
        registro = (REPO / "scripts" / "dw" / "registro.py").read_text(encoding="utf-8")
        self.assertEqual(patron.findall(registro), [])
        cierre = (REPO / "scripts" / "dw" / "cierre.py").read_text(encoding="utf-8")
        hallados = [(i + 1, linea) for i, linea in enumerate(cierre.splitlines()) if patron.search(linea)]
        # Solo el preexistente de _actualizar_skill_instalada (aviso best-effort
        # al PO y al PM tras el pull de la skill); nada nuevo en mergear.
        self.assertEqual(len(hallados), 1)
        self.assertIn("[pm] if pm else", hallados[0][1])

    def test_doc_sin_resincronizacion_manual(self):
        skill = (REPO / "SKILL.md").read_text(encoding="utf-8")
        self.assertNotIn("se reubica y se vuelve a registrar", skill)
        self.assertIn("solo si mergear rechaza por conflicto de texto", skill)


if __name__ == "__main__":
    unittest.main()
