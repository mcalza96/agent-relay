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
        let tmp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let base = relay_core::fs::canonical(tmp.path()).map_err(|e| e.to_string())?;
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
        let dir = base.join(".scrum-worktrees").join("app").join(ID);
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
                .join("scrum-dev.json"),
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
        let o = Command::new(env!("CARGO_BIN_EXE_relay"))
            .current_dir(&self.dir)
            .env("SCRUM_GESTION", &self.gestion)
            .env_remove("AGENT_RELAY_BUZON")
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

    fn reporte(&self) -> String {
        std::fs::read_to_string(
            self.gestion
                .join("epic-x")
                .join("reports")
                .join(format!("{TICKET}.md")),
        )
        .unwrap_or_default()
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
         comando = \"true\"\n\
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
         comando = \"true\"\n\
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
         comando = \"true\"\n\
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
         comando = \"true\"\n\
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
