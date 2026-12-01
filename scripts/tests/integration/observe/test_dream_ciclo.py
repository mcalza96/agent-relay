"""DREAM-CICLO (git real): la hora del merge sale de `git log` del commit
verificado. Esa clase se mudó a `integration/` porque crea un repo con git y
consulta `git log` como proceso real (protocolo-tests); el resto de `ciclo`
sigue en `unit/observe/test_dream_ciclo.py`. `Base` se replica para que ambos
archivos sean independientes; los asserts y los nombres no cambian.
"""
import json
import os
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import observe.dream as dream  # noqa: E402
from integracion import integracion  # noqa: E402
from worktree_fixture import lento  # noqa: E402


def _epoch(iso):
    import datetime
    return int(datetime.datetime.fromisoformat(iso).timestamp())


def _fila_dev(sid, ticket, inicio, duracion_s):
    return {"gen_ai.conversation.id": sid, "titulo": f"dev {ticket}",
            "rol": "dev", "ticket": ticket, "inicio": inicio,
            "duracion_s": duracion_s,
            "firmas": [], "archivo": f".sesiones/2026-11/{sid}.jsonl.gz",
            "esquema": 1}


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.gestion = os.path.join(self.tmp.name, "gestion")
        os.makedirs(self.gestion)

    def tearDown(self):
        self.tmp.cleanup()

    def metricas(self, filas):
        base = os.path.join(self.gestion, ".sesiones")
        os.makedirs(base, exist_ok=True)
        with open(os.path.join(base, "metricas.jsonl"), "a",
                  encoding="utf-8") as f:
            for fila in filas:
                f.write(json.dumps(fila, ensure_ascii=False) + "\n")

    def lanzar(self, entradas):
        qdir = os.path.join(self.gestion, "inbox", ".lanzar")
        os.makedirs(qdir, exist_ok=True)
        with open(os.path.join(qdir, "log"), "a", encoding="utf-8") as f:
            for e in entradas:
                f.write(json.dumps(e, ensure_ascii=False) + "\n")

    def recibo(self, rid, status="closed", mtime_iso=None, extras=None):
        qdir = os.path.join(self.gestion, "inbox", ".lanzar")
        os.makedirs(qdir, exist_ok=True)
        path = os.path.join(qdir, f"{rid}.delivery")
        datos = {"id": rid, "status": status,
                 "project": "/tmp/inexistente"}
        if extras:
            datos.update(extras)
        with open(path, "w", encoding="utf-8") as f:
            json.dump(datos, f)
        if mtime_iso is not None:
            epoch = _epoch(mtime_iso)
            os.utime(path, (epoch, epoch))
        return path


@integracion
@lento('crea repo con git init y consulta git log reales')
class ReworkMergeGitLog(Base):
    """Rework M-680 fix 3: el merge sale de la hora del merge en main
    (`git log` del commit verificado) si está disponible; si no, del
    mtime del recibo (que cambia con copia/retoque)."""

    def _repo_con_merge(self, cuando_iso):
        repo = os.path.join(self.tmp.name, "repo")
        env = dict(os.environ, GIT_AUTHOR_DATE=cuando_iso,
                   GIT_COMMITTER_DATE=cuando_iso)
        subprocess.run(["git", "init", "-q", repo], check=True)
        subprocess.run(["git", "-C", repo, "-c", "user.email=t@t.cl",
                        "-c", "user.name=t", "commit", "--allow-empty",
                        "-m", "Merge pull request #9 from t/rama"],
                       check=True, env=env, capture_output=True)
        sha = subprocess.run(
            ["git", "-C", repo, "rev-parse", "HEAD"], check=True,
            capture_output=True, text=True).stdout.strip()
        return repo, sha

    def test_merge_prefiere_git_log(self):
        # S1 09:05+420 (fin 09:12), merge real 12:00 en main,
        # recibo retocado con mtime 15:00.
        # v1 (solo mtime): merge = 15:00-09:12 = 20880, total 21600.
        repo, sha = self._repo_con_merge("2026-11-18T12:00:00-03:00")
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T6",
                       "session": "s1", "id": "T6--PM-x--1"}])
        self.metricas([_fila_dev("s1", "T6", "2026-11-18T09:05:00-03:00",
                                   420)])
        self.recibo("T6--PM-x--1", mtime_iso="2026-11-18T15:00:00-03:00",
                    extras={"project": repo, "verified": sha})
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T6 |")][0]
        self.assertEqual(
            fila, "T6 | 420 | 0 | 0 | 10080 | 10800 | 0")

    def test_merge_cae_a_mtime_sin_git(self):
        # sha inexistente en un proyecto inexistente: mtime manda.
        self.lanzar([{"ts": "2026-11-18T09:00:00-03:00", "ticket": "T6",
                       "session": "s1", "id": "T6--PM-x--1"}])
        self.metricas([_fila_dev("s1", "T6", "2026-11-18T09:05:00-03:00",
                                   420)])
        self.recibo("T6--PM-x--1", mtime_iso="2026-11-18T12:00:00-03:00",
                    extras={"project": "/tmp/inexistente",
                            "verified": "0" * 40})
        salida = dream.ciclo(self.gestion)
        fila = [l for l in salida.splitlines()
                if l.startswith("T6 |")][0]
        self.assertEqual(
            fila, "T6 | 420 | 0 | 0 | 10080 | 10800 | 0")


if __name__ == "__main__":
    unittest.main()
