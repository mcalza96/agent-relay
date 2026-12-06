"""PULSO-MERGES-REALES: PULSO cuenta los merges de main, incluidos los a mano.

Candados del ticket (dueño, 2026-11-26):
1. Repo con 3 merges en main hoy (2 con fila `mergear-total` y 1 directo, sin
   fila): PULSO dice 3 mergeadas hoy, no 2. Rojo sin el fix.
2. Un merge de ayer no cuenta hoy; el mismo PR con fila de `mergear` y commit
   en main cuenta 1 (se agrupa por número de PR).
3. PROYECTOS muestra la columna «mergeadas hoy» alineada con `estilo.tabla`.

Fuente única: `git log --first-parent origin/main`, sin fetch nuevo. La fila
`mergear-total` nunca suma un merge por sí sola: solo nombra el ticket.
"""
import datetime
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.style as estilo       # noqa: E402
import observe.panel as panel        # noqa: E402
import observe.pulse as pulso        # noqa: E402
import core.records as registros    # noqa: E402
from integracion import integracion  # noqa: E402  (repo git real)
from worktree_fixture import lento  # noqa: E402  (frontera: declara el proceso)

AHORA = datetime.datetime(2026, 11, 26, 16, 0, 0,
                          tzinfo=datetime.timezone(datetime.timedelta(hours=-3)))


class RegistroFalso:
    """Registro de un solo proyecto para `PanelMaquina` (sin gestion real)."""

    def __init__(self, repo, gestion):
        self.entrada = {"repo": repo, "gestion": gestion}

    def lista(self, casa=None):
        return [self.entrada]


class Base(unittest.TestCase):
    def setUp(self):
        temporal = tempfile.TemporaryDirectory()
        self.addCleanup(temporal.cleanup)
        self.raiz = temporal.name
        self.repo = os.path.join(self.raiz, "proyecto")
        self.gestion = os.path.join(self.raiz, "gestion")
        os.makedirs(self.gestion)
        os.makedirs(os.path.join(self.gestion, ".sesiones"))
        os.makedirs(os.path.join(self.gestion, "inbox", ".lanzar"))
        self.ts = AHORA.timestamp()
        subprocess.run(["git", "init", "-qb", "main", self.repo], check=True,
                       capture_output=True)
        self.git("commit", "--allow-empty", "-qm", "base")
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")

    def git(self, *args, cuando=None, check=True):
        env = dict(os.environ, GIT_AUTHOR_NAME="T", GIT_AUTHOR_EMAIL="t@t",
                   GIT_COMMITTER_NAME="T", GIT_COMMITTER_EMAIL="t@t")
        if cuando is not None:
            sello = cuando.strftime("%Y-%m-%dT%H:%M:%S%z")
            env["GIT_AUTHOR_DATE"] = sello
            env["GIT_COMMITTER_DATE"] = sello
        return subprocess.run(["git", "-C", self.repo, *args], env=env,
                              check=check, capture_output=True, text=True)

    def cuando(self, minutos):
        return datetime.datetime.fromtimestamp(self.ts - minutos * 60,
                                               AHORA.tzinfo)

    def iso(self, minutos):
        return self.cuando(minutos).isoformat()

    def merge(self, asunto, minutos):
        """Merge en `origin/main` con fecha controlada (sin tocar la red)."""
        self.git("commit", "--allow-empty", "-qm", asunto,
                 cuando=self.cuando(minutos))
        self.git("update-ref", "refs/remotes/origin/main", "HEAD")

    def gates(self, filas):
        ruta = registros.ruta(self.gestion, "gates")
        os.makedirs(os.path.dirname(ruta), exist_ok=True)
        with open(ruta, "w", encoding="utf-8") as f:
            f.write("\n".join(json.dumps(x, ensure_ascii=False) for x in filas) + "\n")

    def foto(self, repo=None):
        cual = self.repo if repo is None else repo
        estado = pulso.Pulso(self.gestion, ahora=AHORA, repo=cual)
        return estado.foto()

    def merges_hoy(self, repo=None):
        return self.foto(repo)["ventanas"]["hoy"]["flujo"]["merges"]


@integracion
@lento('git real: el candado exige commits con fecha en un repo temporal')
class MergesTest(Base):
    def test_tres_merges_hoy_incluido_el_hecho_a_mano(self):
        """Candado 1: dos por `mergear` y uno directo dan 3, no 2."""
        self.merge("Merge pull request #445 from x/a", 40)
        self.merge("Merge pull request #446 from x/b", 30)
        self.merge("Merge pull request #457 from x/c", 20)   # sin fila de gates
        self.gates([
            {"inicio": self.iso(40), "etapa": "mergear-total", "ticket": "T-1",
             "pr": 445, "resultado": "ok"},
            {"inicio": self.iso(30), "etapa": "mergear-total", "ticket": "T-2",
             "pr": 446, "resultado": "ok"},
        ])
        self.assertEqual(self.merges_hoy(), 3)
        self.assertEqual(self.foto()["ventanas"]["1h"]["flujo"]["merges"], 3)

    def test_merge_de_ayer_no_cuenta_y_mismo_pr_cuenta_una(self):
        """Candado 2: ayer fuera de hoy; PR con fila y commit cuenta 1."""
        self.merge("Merge pull request #400 from x/ayer", 24 * 60 + 5)
        self.merge("Merge pull request #401 from x/hoy", 15)
        self.gates([
            {"inicio": self.iso(15), "etapa": "mergear-total", "ticket": "T-9",
             "pr": 401, "resultado": "ok"},
            {"inicio": self.iso(24 * 60 + 5), "etapa": "mergear-total",
             "ticket": "T-8", "pr": 400, "resultado": "ok"},
        ])
        self.assertEqual(self.merges_hoy(), 1)

    def test_fila_de_mergear_sin_commit_en_main_no_cuenta(self):
        """La fila de `mergear-total` no es fuente: no suma si no hay merge."""
        self.gates([
            {"inicio": self.iso(5), "etapa": "mergear-total", "ticket": "T-7",
             "pr": 999, "resultado": "ok"},
        ])
        self.assertEqual(self.merges_hoy(), 0)

    def test_squash_con_numero_de_pr_tambien_cuenta(self):
        self.merge("arregla el panel (#520)", 10)
        self.assertEqual(self.merges_hoy(), 1)

    def test_sin_repo_sigue_la_fuente_del_registro(self):
        """Una gestion sin repo no puede mirar main: usa `mergear-total`."""
        self.gates([
            {"inicio": self.iso(10), "etapa": "mergear-total", "ticket": "T-1",
             "pr": 1, "resultado": "ok"},
            {"inicio": self.iso(20), "etapa": "mergear-total", "ticket": "T-2",
             "pr": 2, "resultado": "ok"},
        ])
        self.assertEqual(self.merges_hoy(repo=""), 2)

    def test_no_pide_fetch_y_lee_origin_main_por_primer_padre(self):
        vistos = []

        def git_falso(repo, *args):
            vistos.append(args)
            return (f"{int(self.cuando(5).timestamp())}\t"
                    "Merge pull request #701 from x/a\n"
                    f"{int(self.cuando(4).timestamp())}\t"
                    "Merge pull request #701 from x/a")

        estado = pulso.Pulso(self.gestion, ahora=AHORA, repo=self.repo,
                             git=git_falso)
        self.assertEqual(estado.foto()["ventanas"]["hoy"]["flujo"]["merges"], 1)
        self.assertTrue(vistos)
        self.assertTrue(all("fetch" not in a for a in vistos))
        self.assertTrue(all(a[0] == "log" and "--first-parent" in a
                            and a[-1] == "origin/main" for a in vistos))


@integracion
@lento('git real: la tabla de PROYECTOS lee los merges del repo temporal')
class ProyectosTest(Base):
    def test_columna_mergeadas_hoy_alineada_con_la_tabla_unica(self):
        """Lock 3: PROJECTS shows the column, aligned by the single table."""
        self.merge("Merge pull request #510 from x/a", 10)
        self.gates([])
        estado = panel.PanelMaquina(
            registro=RegistroFalso(self.repo, self.gestion), ahora=AHORA)
        foto = estado.refresco()
        self.assertEqual(foto["proyectos"][0]["merges_hoy"], 1)
        plano = estilo.Modo(color=False, unicode=True)
        texto = panel.render_maquina(foto, 120, modo=plano)
        self.assertIn("mergeadas hoy", texto)
        cabecera = next(linea for linea in texto.splitlines()
                        if "mergeadas hoy" in linea)
        fila = next(linea for linea in texto.splitlines()
                    if "proyecto · gestion" in linea)
        inicio = cabecera.index("mergeadas hoy")
        fin = inicio + len("mergeadas hoy")
        self.assertEqual(fila[inicio:fin].strip(), "1")
        self.assertIn("barra devs/cupo", texto)
        self.assertIn("PRs en espera", texto)
        self.assertTrue(all(estilo.ancho_visible(x) <= 120
                            for x in texto.splitlines()))


if __name__ == "__main__":
    unittest.main()
