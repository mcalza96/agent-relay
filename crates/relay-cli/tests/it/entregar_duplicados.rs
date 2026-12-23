//! MAPA-DUPLICADOS-ENTREGA: `entregar` corre `[mapa] duplicados` sobre el
//! diff y deja el aviso en el reporte de entrega (`## Posibles
//! duplicados`), sin bloquear nunca la entrega. Proveedores dobles
//! (`echo`/`false`), sin Python y aserciones sobre el resultado en el
//! reporte: en `main` sin la funcionalidad estos tests fallan por la
//! aserción, no por error de compilación.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const ID: &str = "RT-1--PM-x--001";
const TICKET: &str = "RT-1";

fn correr(dir: &Path, prog: &str, args: &[&str]) -> Result<String, String> {
    let o = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!(
            "{prog} {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// App checkout + request worktree + launch record, like `entregar_cli`,
/// plus the ticket and its report in gestion (the report must cite the
/// delivered SHA and carry the decisions section to pass the rules).
struct Mundo {
    _tmp: tempfile::TempDir,
    base_sha: String,
    gestion: PathBuf,
    root: PathBuf,
    dir: PathBuf,
    tip: String,
}

impl Mundo {
    fn nuevo(config_proyecto: &str) -> Result<Self, String> {
        Self::nuevo_con(|_| config_proyecto.to_string())
    }

    /// Like [`Mundo::nuevo`], with the config built from the temp base
    /// directory (where a test leaves its provider double).
    fn nuevo_con(config: impl FnOnce(&Path) -> String) -> Result<Self, String> {
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let base = relay_core::fs::canonical(tmp.path()).map_err(|e| e.to_string())?;
        std::env::set_var("AGENT_RELAY_DIR", base.join(".agent-relay"));
        let config_proyecto = config(&base);
        let config_proyecto = config_proyecto.as_str();
        let app = base.join("app");
        let gestion = base.join("gestion");
        let root = gestion.join("inbox");
        std::fs::create_dir_all(root.join(".lanzar")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(app.join(".agent-relay")).map_err(|e| e.to_string())?;
        std::fs::write(
            app.join(".agent-relay").join("proyecto.toml"),
            config_proyecto,
        )
        .map_err(|e| format!("proyecto.toml: {e}"))?;
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@example.test"],
            &["config", "user.name", "T"],
            &["config", "commit.gpgsign", "false"],
            &["config", "core.hooksPath", "/dev/null"],
            &["commit", "-q", "--allow-empty", "-m", "base"],
        ] {
            correr(&app, "git", args)?;
        }
        let base_sha = correr(&app, "git", &["rev-parse", "HEAD"])?;
        let dir = relay_core::fs::worktrees_root(&app).join(ID);
        let rama = format!("dev/{ID}");
        correr(
            &app,
            "git",
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                &rama,
                &dir.to_string_lossy(),
                "main",
            ],
        )?;
        std::fs::write(dir.join("hecho.txt"), "x\n").map_err(|e| e.to_string())?;
        correr(&dir, "git", &["add", "hecho.txt"])?;
        correr(&dir, "git", &["commit", "-q", "-m", "entrega"])?;
        let tip = correr(&dir, "git", &["rev-parse", "HEAD"])?;
        let entry = json!({"id": ID, "ticket": TICKET, "project": app.to_string_lossy(),
            "branch": rama, "base": base_sha, "gestion": gestion,
            "directory": dir.to_string_lossy(), "session": "ses-1",
            "harness": "sin-lector", "pm": "PM-x"});
        std::fs::write(
            app.join(".git")
                .join("worktrees")
                .join(ID)
                .join("relay-dev.json"),
            entry.to_string(),
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(root.join(".lanzar").join("log"), format!("{entry}\n"))
            .map_err(|e| e.to_string())?;
        let epic = gestion.join("epic-x");
        std::fs::create_dir_all(epic.join("tickets")).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(epic.join("reports")).map_err(|e| e.to_string())?;
        std::fs::write(
            epic.join("tickets").join(format!("{TICKET}.md")),
            "# RT-1\n",
        )
        .map_err(|e| e.to_string())?;
        std::fs::write(
            epic.join("reports").join(format!("{TICKET}.md")),
            format!("# RT-1\n\nSHA: `{tip}`\n\n## Decisiones fuera del ticket\n\nNinguna.\n"),
        )
        .map_err(|e| e.to_string())?;
        Ok(Mundo {
            _tmp: tmp,
            base_sha,
            gestion,
            root,
            dir,
            tip,
        })
    }

    fn entregar(&self) -> (i32, String, String) {
        self.entregar_env(&[])
    }

    /// [`Self::entregar`] with extra environment for the child (`PATH`
    /// carrying a stub, ...).
    fn entregar_env(&self, env: &[(&str, &str)]) -> (i32, String, String) {
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.dir)
            .env("AGENT_RELAY_GESTION", &self.gestion)
            .env_remove("AGENT_RELAY_BUZON")
            .envs(env.iter().copied())
            .args([
                "dev_worktree",
                "entregar",
                &self.root.to_string_lossy(),
                "--pedido",
                ID,
                "--commit",
                &self.tip,
            ])
            .output();
        match o {
            Ok(o) => (
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stdout).to_string(),
                String::from_utf8_lossy(&o.stderr).to_string(),
            ),
            Err(e) => (-1, String::new(), e.to_string()),
        }
    }

    /// [`Self::entregar`] with `shims` first on `PATH`: a test's mcview
    /// double, never the machine's. Joined with the platform separator
    /// (`;` on Windows) through testkit, never a hand-written `:`.
    fn entregar_con_shims(&self, shims: &Path) -> (i32, String, String) {
        let ruta = relay_core::testkit::bin::path_prepending(shims);
        self.entregar_env(&[("PATH", ruta.as_str())])
    }

    fn reporte(&self) -> String {
        std::fs::read_to_string(
            self.gestion
                .join("epic-x")
                .join("reports")
                .join(format!("{TICKET}.md")),
        )
        .unwrap_or_default()
    }

    fn agregar_al_reporte(&self, extra: &str) -> Result<(), String> {
        let ruta = self
            .gestion
            .join("epic-x")
            .join("reports")
            .join(format!("{TICKET}.md"));
        std::fs::write(&ruta, format!("{}\n{extra}", self.reporte())).map_err(|e| e.to_string())
    }

    fn tick_log(&self) -> String {
        std::fs::read_to_string(self.root.join(".lanzar").join("tick.log")).unwrap_or_default()
    }

    fn arbol(&self, sha: &str) -> String {
        correr(&self.dir, "git", &["rev-parse", &format!("{sha}^{{tree}}")])
            .unwrap_or_default()
            .trim()
            .to_string()
    }

    /// Fila verde `completa` para `tree`, como la que deja un gate
    /// fusionado: la entrega completa por `completar` (y su `[listo]`).
    fn evidencia_verde(&self, tree: &str) -> Result<(), String> {
        let fila = json!({"proyecto": "app", "tree": tree, "resultado": "ok",
            "modo": "completa", "sha": self.tip, "inicio": "2026-01-01T00:00:00+00:00",
            "duracion_s": 1.0, "salida_por_hilo": true});
        relay_log::gate::record_at(&self.gestion, &fila)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn buzon_pm(&self) -> String {
        std::fs::read_to_string(self.root.join("PM-x.md")).unwrap_or_default()
    }
}

/// Criterio 1: con un proveedor doble que lista un duplicado, el reporte
/// trae `## Posibles duplicados` con la línea del proveedor (con `{base}`
/// ya sustituido) y la entrega no se bloquea.
#[test]
fn el_doble_proveedor_deja_la_seccion_y_no_bloquea() -> Result<(), String> {
    let m = Mundo::nuevo(
        "gate_entrega = [\"exit 1\"]\n\
         [mapa]\n\
         duplicados = \"echo dup_nuevo -> crates/previo.rs:7 sim=0.91 {base}\"\n\
         timeout_s = 5\n",
    )?;
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let corto: Value = serde_json::from_str(out.trim()).map_err(|e| format!("resumen: {e}"))?;
    assert_eq!(corto["status"], json!("gate-encolado"), "{corto}");
    let reporte = m.reporte();
    assert!(
        reporte.contains("## Posibles duplicados"),
        "el reporte trae la sección:\n{reporte}"
    );
    assert!(
        reporte.contains("dup_nuevo -> crates/previo.rs:7 sim=0.91"),
        "la línea del proveedor llega tal cual:\n{reporte}"
    );
    assert!(
        reporte.contains(&m.base_sha),
        "{{base}} llega sustituido por la base del pedido:\n{reporte}"
    );
    let tick = m.tick_log();
    assert!(
        tick.contains("mapa-duplicados proveedor=echo candidatos=1"),
        "el evento de medición queda en el tick log:\n{tick}"
    );
    Ok(())
}

/// Criterio 2: si el proveedor falla, la entrega pasa igual y el reporte
/// trae el motivo, sin la sección de posibles duplicados.
#[test]
fn si_el_proveedor_falla_la_entrega_pasa_y_el_reporte_trae_el_motivo() -> Result<(), String> {
    let m = Mundo::nuevo(
        "gate_entrega = [\"exit 1\"]\n\
         [mapa]\n\
         duplicados = \"false\"\n\
         timeout_s = 5\n",
    )?;
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let reporte = m.reporte();
    assert!(
        reporte.contains("Duplicados no revisados: motivo=fallo"),
        "el reporte trae el motivo:\n{reporte}"
    );
    assert!(
        !reporte.contains("## Posibles duplicados"),
        "sin sección cuando el proveedor falla:\n{reporte}"
    );
    assert!(
        m.tick_log()
            .contains("mapa-duplicados omitido proveedor=false motivo=fallo"),
        "el evento omitido queda en el tick log:\n{}",
        m.tick_log()
    );
    Ok(())
}

/// MAPA-FIRMA-PO: el aviso `[listo]` al PM trae el mismo bloque de
/// duplicados que `entregar` dejó en el reporte (sin volver a correr
/// el comando), cuando la entrega completa por evidencia verde.
#[test]
fn el_aviso_listo_al_pm_trae_el_bloque_de_duplicados() -> Result<(), String> {
    let m = Mundo::nuevo(
        "gate_entrega = [\"exit 1\"]\n\
         [mapa]\n\
         duplicados = \"echo dup_nuevo -> crates/previo.rs:7 sim=0.91\"\n\
         timeout_s = 5\n",
    )?;
    m.evidencia_verde(&m.arbol(&m.tip))?;
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let buzon = m.buzon_pm();
    assert!(
        buzon.contains(&format!("[listo] {TICKET} {}", m.tip)),
        "{buzon}"
    );
    assert!(buzon.contains("## Posibles duplicados"), "{buzon}");
    assert!(
        buzon.contains("dup_nuevo -> crates/previo.rs:7 sim=0.91"),
        "{buzon}"
    );
    Ok(())
}

/// MAPA-FIRMA-PO: si el proveedor falla, el `[listo]` al PM trae la
/// línea con el motivo, nunca silencio.
#[test]
fn el_aviso_listo_al_pm_trae_el_motivo_sin_mapa() -> Result<(), String> {
    let m = Mundo::nuevo(
        "gate_entrega = [\"exit 1\"]\n\
         [mapa]\n\
         duplicados = \"false\"\n\
         timeout_s = 5\n",
    )?;
    m.evidencia_verde(&m.arbol(&m.tip))?;
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let buzon = m.buzon_pm();
    assert!(buzon.contains("sin mapa de duplicados (fallo)"), "{buzon}");
    assert!(!buzon.contains("## Posibles duplicados"), "{buzon}");
    Ok(())
}

/// Sin `[mapa] duplicados` en la config: la entrega pasa y el reporte
/// trae el motivo `sin-config` (falla abierto).
#[test]
fn sin_config_el_reporte_trae_sin_config_y_no_bloquea() -> Result<(), String> {
    let m = Mundo::nuevo("gate_entrega = [\"exit 1\"]\n")?;
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let reporte = m.reporte();
    assert!(
        reporte.contains("Duplicados no revisados: motivo=sin-config"),
        "el reporte trae el motivo:\n{reporte}"
    );
    Ok(())
}

/// GEMELOS-ANTES-DE-ENTREGAR: a provider double that prints `salida` as
/// its structured output and counts every run in `<base>/cuenta`.
fn con_doble(salida: &str) -> impl FnOnce(&Path) -> String + '_ {
    move |base: &Path| {
        let _ = std::fs::write(base.join("salida.json"), salida);
        let _ = std::fs::write(
            base.join("doble.sh"),
            "#!/bin/sh\necho x >> \"$(dirname \"$0\")/cuenta\"\ncat \"$(dirname \"$0\")/salida.json\"\n",
        );
        format!(
            "gate_entrega = [\"exit 1\"]\n\
             [mapa]\n\
             duplicados = \"sh {} {{base}}\"\n\
             timeout_s = 5\n",
            relay_core::testkit::bin::shell_path(&base.join("doble.sh"))
        )
    }
}

const UN_GEMELO: &str = r#"{"verdict":"review","duplicacion_introducida":[{"name":"hijos_nuevo","file":"src/nuevo.rs","area":"core","jaccard":1.0,"twin":"hijos_viejo (src/viejo.rs)"}]}"#;

fn cuenta(m: &Mundo) -> usize {
    m.gestion
        .parent()
        .map(|b| std::fs::read_to_string(b.join("cuenta")).unwrap_or_default())
        .unwrap_or_default()
        .lines()
        .count()
}

/// (a) A new function with a structural twin and no `## Gemelos` in the
/// report: the delivery goes on and warns naming the pair and the project
/// command (BUROCRACIA-DEV, dueño 2026-12-21: the lenses judge it).
#[test]
fn gemelo_sin_porque_avisa_nombrando_el_par() -> Result<(), String> {
    let m = Mundo::nuevo_con(con_doble(UN_GEMELO))?;
    let (rc, out, err) = m.entregar();
    let salida = format!("{out}{err}");
    assert_eq!(rc, 0, "{salida}");
    assert!(
        !out.contains("[regla:mapas]"),
        "the warning stays off the JSON summary:\n{out}"
    );
    assert!(salida.contains("[regla:mapas]"), "{salida}");
    assert!(salida.contains("[mapa] duplicados"), "{salida}");
    assert!(
        salida.contains("hijos_nuevo (src/nuevo.rs) → hijos_viejo (src/viejo.rs)"),
        "el aviso nombra el par:\n{salida}"
    );
    assert!(salida.contains("## Gemelos"), "{salida}");
    assert!(
        !salida.contains("mcview"),
        "el núcleo no nombra herramientas:\n{salida}"
    );
    Ok(())
}

/// (b) The same delivery with `## Gemelos` and one line per pair passes,
/// and the pair still reaches the report's duplicate section.
#[test]
fn gemelo_con_porque_en_el_reporte_pasa() -> Result<(), String> {
    let m = Mundo::nuevo_con(con_doble(UN_GEMELO))?;
    m.agregar_al_reporte(
        "\n## Gemelos\n\n- hijos_nuevo → hijos_viejo: viven en crates de test distintos\n",
    )?;
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let reporte = m.reporte();
    assert!(reporte.contains("## Gemelos"), "{reporte}");
    assert!(reporte.contains("## Posibles duplicados"), "{reporte}");
    assert!(
        reporte.contains("hijos_nuevo (src/nuevo.rs) → hijos_viejo (src/viejo.rs)"),
        "{reporte}"
    );
    Ok(())
}

const UN_CUERPO: &str = r#"{"verdict":"clean","duplicacion_introducida":[],"changed_symbols":[{"symbol":"decidir","loc":"src/dec.rs:1","end_line":3,"change":"body","callers_outside_diff":["src/app.rs:7"],"callers_total":1},{"symbol":"firma","loc":"src/dec.rs:5","end_line":6,"change":"signature","callers_outside_diff":["src/app.rs:9"],"callers_total":1}]}"#;

/// LLAMADORES-CHANGED-SYMBOLS: a changed body with a caller outside the
/// diff and no `## Llamadores` warns naming the function and its caller,
/// read from the same structured output as the twins; a changed signature
/// is the compiler's, never asked for. The delivery goes on (BUROCRACIA-DEV).
#[test]
fn cuerpo_cambiado_sin_llamadores_avisa_y_entrega() -> Result<(), String> {
    let m = Mundo::nuevo_con(con_doble(UN_CUERPO))?;
    let (rc, out, err) = m.entregar();
    let salida = format!("{out}{err}");
    assert_eq!(rc, 0, "{salida}");
    assert!(
        salida.contains("decidir (src/dec.rs:1) ← src/app.rs:7"),
        "{salida}"
    );
    assert!(!salida.contains("firma (src/dec.rs:5)"), "{salida}");
    assert!(salida.contains("## Llamadores"), "{salida}");
    assert_eq!(cuenta(&m), 1, "one structure run per delivery: {salida}");
    Ok(())
}

/// ALCANCE-SOMBRA: the delivery records its scope from the same structured
/// output, one JSON line per delivery, and never refuses for it.
#[test]
fn la_entrega_registra_su_alcance_en_sombra() -> Result<(), String> {
    let m = Mundo::nuevo_con(con_doble(UN_CUERPO))?;
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let texto = std::fs::read_to_string(m.root.join(".lanzar").join("alcance.jsonl"))
        .map_err(|e| e.to_string())?;
    let lineas: Vec<serde_json::Value> = texto
        .lines()
        .map(|l| serde_json::from_str(l).map_err(|e| e.to_string()))
        .collect::<Result<_, _>>()?;
    assert_eq!(lineas.len(), 1, "{texto}");
    let l = &lineas[0];
    assert_eq!(l["commit"], serde_json::json!(m.tip), "{l}");
    assert_eq!(l["simbolos"], 2, "{l}");
    assert_eq!(l["archivos"], 1, "{l}");
    assert_eq!(l["modulos"], 1, "{l}");
    assert_eq!(l["fuera"], 2, "{l}");
    Ok(())
}

/// (c) A provider over its time limit stays fail-open: the delivery passes
/// and the report carries the motive.
#[test]
fn duplicados_en_timeout_pasa_con_la_nota() -> Result<(), String> {
    let m = Mundo::nuevo(
        "gate_entrega = [\"exit 1\"]\n\
         [mapa]\n\
         duplicados = \"sleep 5\"\n\
         timeout_s = 1\n",
    )?;
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let reporte = m.reporte();
    assert!(
        reporte.contains("Duplicados no revisados: motivo=timeout"),
        "{reporte}"
    );
    Ok(())
}

/// (d) One run of the duplicate command per delivery, also when it refuses
/// and when it then passes.
#[test]
fn un_solo_llamado_a_duplicados_por_entrega() -> Result<(), String> {
    let m = Mundo::nuevo_con(con_doble(UN_GEMELO))?;
    // BUROCRACIA-DEV: the twin warns, so the first delivery passes; each
    // `entregar` runs the structure once.
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(cuenta(&m), 1, "un llamado en la entrega");
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(cuenta(&m), 2, "un llamado más en la entrega siguiente");
    Ok(())
}

/// BASE-DE-TRABAJO-UNICA: `{base}` is the dev's merge base with the current
/// main, not the launch base: after syncing with main, the provider must
/// not see main's own functions as the dev's new code.
#[test]
fn la_base_de_duplicados_es_la_base_comun_con_main() -> Result<(), String> {
    let m = Mundo::nuevo(
        "gate_entrega = [\"exit 1\"]\n\
         [mapa]\n\
         duplicados = \"echo base={base}\"\n\
         timeout_s = 5\n",
    )?;
    let app = m
        .gestion
        .parent()
        .map(|b| b.join("app"))
        .ok_or("sin base")?;
    std::fs::write(app.join("de_main.txt"), "m\n").map_err(|e| e.to_string())?;
    correr(&app, "git", &["add", "de_main.txt"])?;
    correr(&app, "git", &["commit", "-q", "-m", "main avanza"])?;
    let main = correr(&app, "git", &["rev-parse", "HEAD"])?;
    correr(
        &app,
        "git",
        &["update-ref", "refs/remotes/origin/main", &main],
    )?;
    correr(&m.dir, "git", &["merge", "-q", "--no-edit", &main])?;
    let sha = correr(&m.dir, "git", &["rev-parse", "HEAD"])?;
    let reporte = m.reporte().replace(&m.tip, &sha);
    std::fs::write(
        m.gestion
            .join("epic-x")
            .join("reports")
            .join(format!("{TICKET}.md")),
        reporte,
    )
    .map_err(|e| e.to_string())?;
    let m = Mundo { tip: sha, ..m };
    let (rc, out, err) = m.entregar();
    assert_eq!(rc, 0, "{out}{err}");
    let reporte = m.reporte();
    assert!(
        reporte.contains(&format!("base={main}")),
        "{{base}} es la base común con main:\n{reporte}"
    );
    assert!(
        !reporte.contains(&format!("base={}", m.base_sha)),
        "{{base}} no es la base del lanzamiento:\n{reporte}"
    );
    Ok(())
}

/// MCVIEW-AUTOMATICO: `entregar` corre el `mcview --diff` del núcleo contra
/// la base de entrega y deja la salida en el reporte que firma el PO.
#[test]
fn el_diff_de_mcview_llega_al_reporte() -> Result<(), String> {
    let m = Mundo::nuevo("gate_entrega = [\"exit 1\"]\n")?;
    m.evidencia_verde(&m.arbol(&m.tip))?;
    let shims = m._tmp.path().join("shims");
    std::fs::create_dir_all(&shims).map_err(|e| e.to_string())?;
    // The double goes through testkit: an extensionless shebang `mcview`
    // answers `sin-programa` on Windows; there it is `mcview.cmd`.
    relay_core::testkit::bin::write_double(
        &shims,
        "mcview",
        "#!/bin/sh\nprintf 'DIFF-STUB %s\\n' \"$*\"\n",
        "@echo off\r\necho DIFF-STUB %*\r\n",
    );
    let (rc, out, err) = m.entregar_con_shims(&shims);
    assert_eq!(rc, 0, "{out}{err}");
    let reporte = m.reporte();
    assert!(reporte.contains("## Diff contra main"), "{reporte}");
    assert!(
        reporte.contains(&format!("DIFF-STUB --json --diff {}", m.base_sha)),
        "el diff llega al reporte con la base de entrega:\n{reporte}"
    );
    assert!(
        m.tick_log().contains("mapa-diff proveedor=mcview chars="),
        "la medición queda en el tick log:\n{}",
        m.tick_log()
    );
    Ok(())
}

/// MCVIEW-AUTOMATICO: si mcview falla, la entrega pasa igual y el reporte
/// trae el motivo: el diff nunca bloquea por sí solo.
#[test]
fn si_el_diff_falla_la_entrega_pasa_y_el_reporte_trae_el_motivo() -> Result<(), String> {
    let m = Mundo::nuevo("gate_entrega = [\"exit 1\"]\n")?;
    m.evidencia_verde(&m.arbol(&m.tip))?;
    let shims = m._tmp.path().join("shims");
    std::fs::create_dir_all(&shims).map_err(|e| e.to_string())?;
    relay_core::testkit::bin::write_double(
        &shims,
        "mcview",
        "#!/bin/sh\nexit 1\n",
        "@echo off\r\nexit /b 1\r\n",
    );
    let (rc, out, err) = m.entregar_con_shims(&shims);
    assert_eq!(rc, 0, "{out}{err}");
    let reporte = m.reporte();
    assert!(
        reporte.contains("Diff no revisado: motivo=fallo"),
        "{reporte}"
    );
    assert!(
        m.tick_log()
            .contains("mapa-diff omitido proveedor=mcview motivo=fallo"),
        "{}",
        m.tick_log()
    );
    Ok(())
}
