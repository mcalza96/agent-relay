#!/usr/bin/env python3
"""Medición de SELECCION-FINA: ¿cuántos tests seleccionaría un grafo fino?

Compara, sobre las filas `gate.finished` de etapa `entrega` de `eventos.db`, la
selección por crate de hoy (grafo cargo) contra una selección fina por binario
de test: para cada archivo tocado, los binarios que mcview demuestra que lo
alcanzan con evidencia firme (aristas inequívocas), más los binarios unitarios
del crate del archivo. Fail-closed: un archivo sin evidencia firme cae a la
selección por crate de hoy, igual que un archivo que no sea fuente ni test.

Solo lee: git del proyecto, `eventos.db` (mode=ro), `cargo nextest list` y
`mcview`. Cachea nextest y la alcanzabilidad en --cache para no repetirlos.

Uso:
  python3 scripts/medir-seleccion-fina.py \
      --gestion /Users/yo/agent-relay-gestion/inbox \
      --proyecto /Users/yo/agent-relay
"""
import argparse
import collections
import glob
import json
import os
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import tomllib

GIT = ["git"]


def correr(args, cwd):
    r = subprocess.run(args, cwd=cwd, capture_output=True, text=True)
    if r.returncode != 0:
        return None
    return r.stdout


def git(proyecto, *args):
    return correr(GIT + list(args), proyecto)


def ruta_db(gestion):
    if gestion.endswith(".db"):
        return gestion
    for cand in (os.path.join(gestion, ".relay", "eventos.db"),
                 os.path.join(gestion, "inbox", ".relay", "eventos.db")):
        if os.path.exists(cand):
            return cand
    sys.exit(f"no encuentro eventos.db bajo {gestion}")


def filas(db, desde, hasta):
    q = ("select id, ticket, json_extract(datos,'$.sha') sha, "
         "json_extract(datos,'$.fusion') fusion, "
         "json_extract(datos,'$.junit.tests') tests, "
         "json_extract(datos,'$.resultado') resultado, "
         "json_extract(datos,'$.fallos') fallos, "
         "json_extract(datos,'$.suite_s') suite_s "
         "from eventos where tipo='gate.finished' "
         "and json_extract(datos,'$.etapa')='entrega' "
         f"and ts >= '{desde}' and ts < '{hasta}' order by id;")
    con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        cur = con.execute(q)
        cols = [c[0] for c in cur.description]
        return [dict(zip(cols, r)) for r in cur]
    finally:
        con.close()


def deps_de(m):
    out = set()
    tabs = [m.get(t) for t in ("dependencies", "dev-dependencies", "build-dependencies")]
    if isinstance(m.get("target"), dict):
        for t in m["target"].values():
            tabs += [t.get(k) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
    for t in tabs:
        if isinstance(t, dict):
            for k, v in t.items():
                out.add(v.get("package", k) if isinstance(v, dict) else k)
    return out


def grafo(proyecto, head, cache):
    if head in cache:
        return cache[head]
    dirs = [d.split("/", 1)[1] for d in (git(proyecto, "ls-tree", "-d", "--name-only", head, "crates/") or "").split()]
    nombres, crudas = {}, {}
    for c in dirs:
        txt = git(proyecto, "show", f"{head}:crates/{c}/Cargo.toml")
        if txt is None:
            continue
        try:
            m = tomllib.loads(txt)
        except tomllib.TOMLDecodeError:
            continue
        if "package" not in m or "name" not in m["package"]:
            continue
        n = m["package"]["name"]
        nombres[c] = n
        crudas[n] = deps_de(m)
    pk = set(nombres.values())
    cache[head] = (nombres, {p: ds & pk for p, ds in crudas.items()})
    return cache[head]


def dependientes(g, sem):
    out = set(sem)
    while True:
        nuevas = {u for u, ds in g.items() if u not in out and ds & out}
        if not nuevas:
            return out
        out |= nuevas


def catalogo(proyecto, cache, nextest):
    ruta = nextest or os.path.join(cache, "nextest.json")
    if not os.path.exists(ruta):
        os.makedirs(cache, exist_ok=True)
        salida = correr(["cargo", "nextest", "list", "--workspace", "--message-format", "json"], proyecto)
        if salida is None:
            sys.exit("cargo nextest list falló")
        with open(ruta, "w") as f:
            f.write(salida)
    d = json.load(open(ruta))
    cat = collections.Counter()
    for suite in d["rust-suites"].values():
        cat[suite["binary-id"]] += len(suite.get("testcases", {}))
    return cat


def raices(proyecto):
    out = correr(["cargo", "metadata", "--no-deps", "--format-version", "1"], proyecto)
    if out is None:
        sys.exit("cargo metadata falló")
    for p in json.loads(out)["packages"]:
        for t in p["targets"]:
            if "test" not in t["kind"]:
                continue
            src = t["src_path"]
            if os.path.basename(src) == "main.rs" and os.path.basename(os.path.dirname(src)) == t["name"]:
                yield p["name"], t["name"], os.path.dirname(src)
            else:
                yield p["name"], t["name"], src


def alcanzabilidad(proyecto, cache, reach_dir):
    salida = reach_dir or os.path.join(cache, "reach")
    os.makedirs(salida, exist_ok=True)
    for pkg, target, raiz in raices(proyecto):
        rel = os.path.relpath(raiz, proyecto)
        nombre = rel.replace("/", "__")
        ruta = os.path.join(salida, nombre + ".json")
        if not os.path.exists(ruta):
            txt = correr(["mcview", "--json", "--sequence", rel, "--all", "--full"], proyecto)
            if txt is None:
                continue
            with open(ruta, "w") as f:
                f.write(txt)
    por_archivo = collections.defaultdict(set)
    for f in glob.glob(os.path.join(salida, "*.json")):
        nombre = os.path.basename(f)[:-5]
        partes = nombre.split("__")
        if len(partes) < 4 or partes[0] != "crates":
            continue
        target = partes[3]
        if target.endswith(".rs"):
            target = target[:-3]
        bid = f"{partes[1]}::{target}"
        try:
            d = json.load(open(f))
        except json.JSONDecodeError:
            continue
        for i in d.get("reachable_ids", []):
            por_archivo[i.rsplit(":", 2)[0]].add(bid)
    return por_archivo


ARBOL = {"relay-core::primitivas_unicas", "relay-core::single_writer",
         "relay-log::arch", "relay-log::maquina_produccion",
         "relay-engine::it", "relay-gate::humo_entradas", "relay-gate::it"}


def medir(proyecto, db, desde, hasta, cache, nextest, reach):
    cat = catalogo(proyecto, cache, nextest)
    por_archivo = alcanzabilidad(proyecto, cache, reach)
    por_pkg = collections.defaultdict(set)
    for b in cat:
        por_pkg[b.split("::")[0]].add(b)

    def unitarios(pkg):
        return {b for b in por_pkg.get(pkg, set())
                if "::" not in b or b.split("::", 1)[1].startswith("bin/")}

    def dueno_test(f):
        p = f.split("/")
        if "tests" not in p:
            return None
        t = p[p.index("tests") + 1]
        return f"{p[1]}::{t[:-3] if t.endswith('.rs') else t}"

    res, grafos = [], {}
    for r in filas(db, desde, hasta):
        sha = r["sha"]
        if not sha:
            continue
        if r["fusion"]:
            parents = [l.split()[1] for l in (git(proyecto, "cat-file", "-p", r["fusion"]) or "").splitlines()
                       if l.startswith("parent ")]
            base, head = (parents[0] if parents else None), r["fusion"]
        else:
            base = (git(proyecto, "merge-base", sha, "origin/main") or "").strip() or None
            head = sha
            if base == sha:
                base = (git(proyecto, "rev-parse", sha + "^") or "").strip() or None
        if not base:
            continue
        tocados = (git(proyecto, "diff", "--name-only", "--no-renames", base, head) or "").splitlines()
        nombres, g = grafo(proyecto, sha, grafos)
        tocadas = {f.split("/")[1] for f in tocados
                   if f.startswith("crates/") and f.split("/")[1] in nombres}
        sem = {nombres[c] for c in tocadas}
        hoy_pkgs = sorted(dependientes(g, sem)) if sem else ["__TODAS__"]
        H = set(cat) if hoy_pkgs == ["__TODAS__"] else {b for p in hoy_pkgs for b in por_pkg.get(p, set())}
        clausura = {}
        for c in tocadas:
            alcanzados = set(cat) if hoy_pkgs == ["__TODAS__"] else dependientes(g, {nombres[c]})
            clausura[c] = {b for p in alcanzados for b in por_pkg.get(p, set())}

        def fine(estricto):
            if hoy_pkgs == ["__TODAS__"]:
                return set(cat), 0
            out, causas = set(), 0
            for f in tocados:
                if not f.startswith("crates/"):
                    continue
                c = f.split("/")[1]
                if "/tests/" in f:
                    d = dueno_test(f)
                    if d in cat:
                        out.add(d)
                    alcanza = por_archivo.get(f, set())
                    if alcanza:
                        out |= alcanza
                    elif estricto or d not in cat:
                        out |= clausura.get(c, set())
                        causas += 1
                elif "/src/" in f:
                    out |= unitarios(c)
                    if f in por_archivo:
                        out |= por_archivo[f]
                    elif estricto:
                        out |= clausura.get(c, set())
                        causas += 1
                else:
                    out |= clausura.get(c, set())
                    causas += 1
            return out, causas

        F, causas = fine(True)
        Fm, _ = fine(False)
        fallos = r["fallos"]
        if isinstance(fallos, str):
            try:
                fallos = json.loads(fallos)
            except json.JSONDecodeError:
                fallos = []
        fuera = []
        if r["resultado"] == "rojo" and fallos:
            for f0 in fallos:
                bid = f0.split(" > ")[0]
                partes = bid.split("::")
                cand = [bid] if len(partes) <= 2 else [partes[0], "::".join(partes[:2])]
                if not any(c in Fm or c in ARBOL for c in cand):
                    fuera.append(f0)
        res.append(dict(id=r["id"], ticket=r["ticket"], head=head, base=base,
                        fila=r["tests"], resultado=r["resultado"],
                        hoy=sum(cat[b] for b in H),
                        estricta=sum(cat[b] for b in F),
                        media=sum(cat[b] for b in Fm),
                        causas=causas, rojos_fuera=fuera, suite_s=r["suite_s"]))
    return res


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--gestion", required=True, help="inbox de la gestión (o su eventos.db)")
    ap.add_argument("--proyecto", required=True, help="checkout del proyecto")
    ap.add_argument("--desde", default="2026-12-17")
    ap.add_argument("--hasta", default="2026-12-19")
    ap.add_argument("--cache", default=os.path.join(tempfile.gettempdir(), "medicion-seleccion-fina"))
    ap.add_argument("--nextest", help="nextest list JSON ya generado")
    ap.add_argument("--reach", help="directorio con la alcanzabilidad ya generada")
    ap.add_argument("--json", action="store_true", help="imprime las filas en JSON")
    a = ap.parse_args()
    res = medir(a.proyecto, ruta_db(a.gestion), a.desde, a.hasta, a.cache, a.nextest, a.reach)
    if a.json:
        print(json.dumps(res, indent=1))
        return
    print("| fila | ticket | hoy | estricta | media | fallback | rojos fuera |")
    print("|---|---|---|---|---|---|---|")
    for x in res:
        print(f"| {x['id']} | {x['ticket']} | {x['hoy']} | {x['estricta']} | {x['media']} | {x['causas']} | {len(x['rojos_fuera'])} |")
    for k in ("estricta", "media"):
        v = [1 - x[k] / x["hoy"] for x in res if x["hoy"]]
        if not v:
            continue
        q = statistics.quantiles(v, n=4)
        print(f"\n{k}: n={len(v)} mediana={statistics.median(v):.3f} q1={q[0]:.3f} q3={q[2]:.3f} "
              f"ganancia_media={statistics.mean(v):.3f}")
    malos = [(x["ticket"], x["rojos_fuera"]) for x in res if x["rojos_fuera"]]
    print(f"\nrojos fuera de la selección fina (variante media): {len(malos)}")
    for t, fs in malos:
        for f in fs:
            print(f"  {t}: {f}")


if __name__ == "__main__":
    main()
