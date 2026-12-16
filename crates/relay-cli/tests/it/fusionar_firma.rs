//! `relay dev_worktree fusionar` judges the head it is about to merge with
//! the same signature policy as `mergear` (FUSIONAR-FIRMA-HEAD): a head in
//! a protected `[firma]` zone without its own signature is refused before
//! any push, naming the missing signature; the signed head merges as
//! before; a diff outside every zone needs no signature
//! (APPROVALS-TO-PM). A `--fila` whose head differs from `--head` also
//! refuses. The world is `fusionar_cli`'s (bare origin, `gh` double,
//! always-green gate) plus the signature policy determinism of
//! `merge_encolar`: `ui = false` and one protected zone.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn commit_file(dir: &Path, name: &str, body: &str) -> String {
    if let Some(padre) = Path::new(name)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
    {
        std::fs::create_dir_all(dir.join(padre)).unwrap();
    }
    std::fs::write(dir.join(name), body).unwrap();
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", name]);
    git(dir, &["rev-parse", "HEAD"])
}

const PUERTA: &str = r#"#!/bin/sh
mkdir -p r
printf '%s' '<testsuite tests="1" failures="0" errors="0"><testcase classname="m" name="ok"/></testsuite>' > r/a.xml
"#;

const GH: &str = r#"#!/bin/sh
if [ "$1" = "api" ]; then
  n=$(printf '%s' "$2" | sed 's#.*/pulls/##')
  head=$(cat "$GH_DIR/head_$n")
  printf '{"number":%s,"state":"open","draft":false,"merged":false,"title":"T-%s","html_url":"https://github.com/o/app/pull/%s","base":{"ref":"main","repo":{"full_name":"o/app"}},"head":{"ref":"rama-%s","sha":"%s","repo":{"full_name":"o/app"}}}' "$n" "$n" "$n" "$n" "$head"
  exit 0
fi
if [ "$1" = "pr" ] && [ "$2" = "view" ]; then
  cabeza=$(cat "$GH_DIR/head_$3" 2>/dev/null)
  if [ "$(cat "$GH_DIR/state")" != "OPEN" ] && [ -n "$cabeza" ] && git --git-dir="$GH_DIR/../origin.git" log --merges --format=%P main 2>/dev/null | awk -v h="$cabeza" 'NF>1 && $2==h {f=1} END{exit !f}'; then
    printf '{"state":"MERGED","mergeCommit":null}'
  else
    printf '{"state":"OPEN","mergeCommit":null}'
  fi
  exit 0
fi
echo "unexpected gh call: $*" >&2
exit 1
"#;

struct Mundo {
    _tmp: tempfile::TempDir,
    app: PathBuf,
    gestion: PathBuf,
    gh: PathBuf,
    main: String,
}

impl Mundo {
    fn nuevo() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let base: PathBuf = relay_core::fs::canonical(tmp.path()).unwrap();
        let app = base.join("app");
        let bare = base.join("origin.git");
        let gh = base.join("ghbin");
        let gestion = base.join("gestion");
        std::fs::create_dir_all(&gh).unwrap();
        std::fs::create_dir_all(gestion.join("inbox/.lanzar")).unwrap();
        std::fs::create_dir_all(gestion.join(".sesiones")).unwrap();
        std::fs::write(gh.join("gh"), GH).unwrap();
        std::fs::write(gh.join("state"), "MERGED").unwrap();
        Command::new("chmod")
            .arg("+x")
            .arg(gh.join("gh"))
            .output()
            .unwrap();
        std::fs::create_dir_all(&app).unwrap();
        git(&base, &["init", "-q", "--bare", "origin.git"]);
        git(&bare, &["config", "receive.denyNonFastForwards", "true"]);
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec!["config", "user.email", "t@t"],
            vec!["config", "user.name", "t"],
            vec!["config", "commit.gpgsign", "false"],
            vec!["remote", "add", "origin", "https://github.com/o/app.git"],
        ] {
            git(&app, &args);
        }
        git(
            &app,
            &[
                "config",
                &format!("url.{}.insteadOf", relay_core::fs::url_git_local(&bare)),
                "https://github.com/o/app.git",
            ],
        );
        std::fs::create_dir_all(app.join(".agent-relay")).unwrap();
        std::fs::write(
            app.join(".agent-relay/proyecto.toml"),
            "gate = [\"bash fx/puerta.sh\"]\njunit = [\"r/a.xml\"]\nui = false\n[firma]\nzonas = [\"zona/**\"]\n[topes]\ngate_tope_s = 60\n",
        )
        .unwrap();
        std::fs::create_dir_all(app.join("fx")).unwrap();
        std::fs::write(app.join("fx/puerta.sh"), PUERTA).unwrap();
        let gen = Command::new(env!("CARGO_BIN_EXE_relay"))
            .args(["generar"])
            .arg(&app)
            .output()
            .unwrap();
        assert!(
            gen.status.success(),
            "{}",
            String::from_utf8_lossy(&gen.stderr)
        );
        git(&app, &["add", "-A"]);
        git(&app, &["commit", "-q", "-m", "base"]);
        git(&app, &["push", "-q", "origin", "main"]);
        git(&app, &["fetch", "-q", "origin"]);
        let main = git(&app, &["rev-parse", "HEAD"]);
        Mundo {
            _tmp: tmp,
            app,
            gestion,
            gh,
            main,
        }
    }

    /// The delivered receipt that registers `head` as PR 7's head.
    fn entrega(&self, head: &str) {
        let root = self.gestion.join("inbox");
        std::fs::write(
            root.join(".lanzar/log"),
            format!("{}\n", json!({"id": "T-1", "project": self.app})),
        )
        .unwrap();
        std::fs::write(
            root.join(".lanzar/T-1.delivery"),
            json!({"id": "T-1", "pr": 7, "status": "delivered",
                   "pr_head": head, "project": self.app, "commit": head})
            .to_string(),
        )
        .unwrap();
    }

    /// A signature row for PR 7 over exactly `sha`.
    fn firmar(&self, sha: &str, por: &str) {
        let ruta = self.gestion.join(".sesiones").join("aprobaciones.jsonl");
        let linea = json!({"pr": 7, "sha": sha, "por": por}).to_string() + "\n";
        let mut previo = std::fs::read_to_string(&ruta).unwrap_or_default();
        previo.push_str(&linea);
        std::fs::write(&ruta, previo).unwrap();
    }

    fn cabezas(&self, sha: &str) {
        std::fs::write(self.gh.join("head_7"), sha).unwrap();
    }

    fn fila(&self, id: &str, head: &str) {
        let ruta = self.gestion.join(".sesiones").join("gate-cola.jsonl");
        let fila = json!({"id": id, "seq": 1, "proyecto": "app", "tipo": "merge",
            "estado": "encolado", "encolado_ts": 1.0, "pr": 7, "head": head,
            "project": self.app});
        std::fs::write(&ruta, fila.to_string() + "\n").unwrap();
    }

    fn correr(&self, args: &[&str]) -> (i32, String, String) {
        let path = format!("{}:{}", self.gh.display(), std::env::var("PATH").unwrap());
        let home = self._tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_relay"))
            .args(["dev_worktree", "fusionar", "x", "--project"])
            .arg(&self.app)
            .args(args)
            .env("PATH", path)
            .env("HOME", home)
            .env("SCRUM_GESTION", &self.gestion)
            .env("GH_DIR", &self.gh)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).to_string(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    }

    fn origin_main(&self) -> String {
        git(&self.app, &["rev-parse", "origin/main"])
    }
}

#[test]
fn sin_firmada_en_zona_rechaza_sin_push_y_nombra_la_firma() {
    let m = Mundo::nuevo();
    let head = commit_file(&m.app, "zona/a.txt", "protegido");
    m.entrega(&head);
    m.cabezas(&head);
    let (code, out, err) = m.correr(&["--pr", "7", "--head", &head, "--base", &m.main]);
    assert_eq!(code, 2, "{err} {out}");
    assert!(err.contains("faltan aprobaciones"), "{err}");
    assert!(err.contains("tecnica"), "{err}");
    assert!(err.contains(&head), "{err}");
    assert_eq!(m.origin_main(), m.main, "nothing pushed");
}

#[test]
fn con_la_firmada_de_x_fusiona_como_hoy() {
    let m = Mundo::nuevo();
    let head = commit_file(&m.app, "zona/a.txt", "protegido");
    m.entrega(&head);
    m.firmar(&head, "tecnica");
    m.cabezas(&head);
    let (code, out, err) = m.correr(&["--pr", "7", "--head", &head, "--base", &m.main]);
    assert_eq!(code, 0, "{err}");
    let f: String = serde_json::from_str::<serde_json::Value>(&out).unwrap()["fusion"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(m.origin_main(), f);
    let linea = git(&m.app, &["rev-list", "--parents", "-n", "1", &f]);
    let padres: Vec<&str> = linea.split_whitespace().skip(1).collect();
    assert_eq!(padres, vec![m.main.as_str(), head.as_str()]);
}

#[test]
fn fuera_de_las_zonas_no_exige_firma() {
    let m = Mundo::nuevo();
    let head = commit_file(&m.app, "fuera.txt", "libre");
    m.entrega(&head);
    m.cabezas(&head);
    let (code, _out, err) = m.correr(&["--pr", "7", "--head", &head, "--base", &m.main]);
    assert_eq!(code, 0, "{err}");
    assert!(
        git(&m.app, &["rev-parse", "origin/main"]) != m.main,
        "merged without a signature"
    );
}

#[test]
fn una_fila_con_otro_head_rechaza_aunque_el_head_este_firmado() {
    let m = Mundo::nuevo();
    let otra = commit_file(&m.app, "zona/a.txt", "primero");
    let head = commit_file(&m.app, "zona/b.txt", "segundo");
    m.entrega(&head);
    m.firmar(&head, "tecnica");
    m.cabezas(&head);
    m.fila("G-7", &otra);
    let (code, out, err) = m.correr(&[
        "--pr", "7", "--head", &head, "--base", &m.main, "--fila", "G-7",
    ]);
    assert_eq!(code, 2, "{err} {out}");
    assert!(err.contains("--fila G-7"), "{err}");
    assert_eq!(m.origin_main(), m.main, "nothing pushed");
}
