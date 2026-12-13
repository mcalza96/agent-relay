//! `relay away on|off|status|merge` (RUST-DIST-AWAY): the owner-away window.
//!
//! While the window is open the PO lands an urgent fix alone: `on <inbox>
//! --until HH:MM` opens it (owner only; the shell guard keeps blocking
//! `away on` for agents, untouched), `off` closes it, `status` prints it,
//! and `merge <inbox> --pr N` lands a `<po>/*` PR without the owner only
//! while the window is open and every check passes. Fail-closed: each
//! refusal names the first condition that failed.
//!
//! The production-Python net reuses the canonical measurement
//! (`relay_rules::files::neto_python`, the same one the registrar enforces);
//! only the tests half is parsed here, mirroring `away.python_net`, as no
//! canonical Rust equivalent exists. Times are local wall clock gathered
//! once from `date` (no datetime dependency); every pure piece takes the
//! clock as a parameter, so tests inject it. `merge` runs behind the
//! [`Mundo`] seam: production shells out to `gh`/`git` and the delivery
//! gate, tests script a double.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use relay_core::entorno::{Entorno, Sistema};
use relay_git::arbol::Git;

const USO: &str =
    "usage: relay away on|off|status|merge <inbox> [--until HH:MM] [--pr N] [--project PATH]";

use crate::args::tomar as opcion;

/// Local clock reading: epoch seconds plus the local UTC offset in seconds.
#[derive(Debug, Clone, Copy)]
pub struct Reloj {
    pub epoch: i64,
    pub offset: i32,
}

/// The real local clock, gathered once from `date` (UTC fallback).
fn reloj_real() -> Reloj {
    let salida = std::process::Command::new("date")
        .arg("+%s %z")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();
    let mut partes = salida.split_whitespace();
    if let (Some(epoch), Some(zona)) = (partes.next(), partes.next()) {
        if let (Ok(epoch), Some(offset)) = (epoch.parse::<i64>(), desfase(zona)) {
            return Reloj { epoch, offset };
        }
    }
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    Reloj { epoch, offset: 0 }
}

/// `+HHMM`/`-HHMM` to seconds east of UTC.
fn desfase(zona: &str) -> Option<i32> {
    let (signo, resto) = match zona.strip_prefix('+') {
        Some(resto) => (1, resto),
        None => (-1, zona.strip_prefix('-')?),
    };
    if resto.len() != 4 {
        return None;
    }
    let (horas, minutos) = resto.split_at(2);
    let (horas, minutos) = (horas.parse::<i32>().ok()?, minutos.parse::<i32>().ok()?);
    (horas <= 14 && minutos <= 59).then_some(signo * (horas * 3600 + minutos * 60))
}

/// `(epoch, offset)` of `YYYY-MM-DDTHH:MM:SS+HH:MM` (or `Z`); `None` is junk.
pub fn parse_iso(texto: &str) -> Option<(i64, i32)> {
    let (fecha, resto) = texto.split_once('T')?;
    let fecha: Vec<&str> = fecha.split('-').collect();
    let (y, m, d) = match fecha.as_slice() {
        [y, m, d] => (
            y.parse::<i64>().ok()?,
            m.parse::<i64>().ok()?,
            d.parse::<i64>().ok()?,
        ),
        _ => return None,
    };
    let (hora, offset) = if let Some(hora) = resto.strip_suffix('Z') {
        (hora, 0)
    } else if resto.len() > 6 {
        let (hora, zona) = resto.split_at(resto.len() - 6);
        let signo = match zona.as_bytes().first() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return None,
        };
        let (horas, minutos) = zona[1..].split_once(':')?;
        (
            hora,
            signo * (horas.parse::<i32>().ok()? * 3600 + minutos.parse::<i32>().ok()? * 60),
        )
    } else {
        return None;
    };
    let hora: Vec<&str> = hora.split(':').collect();
    let (hh, mm, ss) = match hora.as_slice() {
        [hh, mm, ss] => (
            hh.parse::<i64>().ok()?,
            mm.parse::<i64>().ok()?,
            ss.parse::<i64>().ok()?,
        ),
        _ => return None,
    };
    let dias = relay_core::entorno::dias_desde_civil(y, m, d);
    Some((
        dias * 86_400 + hh * 3600 + mm * 60 + ss - i64::from(offset),
        offset,
    ))
}

/// `YYYY-MM-DDTHH:MM:SS+HH:MM` of an epoch rendered at its opening offset.
pub fn iso_de(epoch: i64, offset: i32) -> String {
    let mut base = relay_gate::delivery::iso_utc((epoch + i64::from(offset)).max(0) as u64);
    base.truncate(base.len() - 6);
    let signo = if offset < 0 { '-' } else { '+' };
    let magnitud = offset.abs();
    format!(
        "{base}{signo}{:02}:{:02}",
        magnitud / 3600,
        (magnitud % 3600) / 60
    )
}

/// `YYYY-MM-DD HH:MM` of an epoch rendered with an offset.
pub fn muestra(epoch: i64, offset: i32) -> String {
    iso_de(epoch, offset)
        .get(..16)
        .unwrap_or("")
        .replace('T', " ")
}

/// Next local `HH:MM` as an epoch: today, or tomorrow when already past.
pub fn fin_tras(epoch_ahora: i64, offset: i32, hh: i64, mm: i64) -> i64 {
    let pared = epoch_ahora + i64::from(offset);
    let cand = pared.div_euclid(86_400) * 86_400 + hh * 3600 + mm * 60 - i64::from(offset);
    if cand <= epoch_ahora {
        cand + 86_400
    } else {
        cand
    }
}

/// Residual-state key of the away window in `eventos.db`
/// (FUENTE-UNICA-S9): the table is the source of truth, the frozen
/// `away.json` file below only fills windows opened before the cut.
const CLAVE_VENTANA: &str = "away";

/// Root owning the window row: the directory whose `.sesiones/` held the
/// legacy file (the gestion for an inbox-dir argument, the mailbox dir
/// for a mailbox-file argument — both shapes the fixture uses).
fn raiz_ventana(inbox: &str) -> PathBuf {
    let archivo = archivo_ventana(inbox);
    archivo
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Payload of the open window: the `estado_residual` row wins, the
/// frozen legacy file answers while no row exists.
fn texto_ventana(inbox: &str) -> Option<String> {
    relay_log::estado::leer(&raiz_ventana(inbox), CLAVE_VENTANA)
        .or_else(|| std::fs::read_to_string(archivo_ventana(inbox)).ok())
}

/// `<inbox-dir>/.sesiones/away.json`, the frozen pre-cut window file.
pub fn archivo_ventana(inbox: &str) -> PathBuf {
    let crudo = PathBuf::from(inbox);
    let abs = if crudo.is_absolute() {
        crudo
    } else {
        std::env::current_dir().unwrap_or_default().join(crudo)
    };
    abs.parent()
        .map(|dir| dir.join(".sesiones").join("away.json"))
        .unwrap_or_else(|| PathBuf::from(".sesiones").join("away.json"))
}

/// Opens the window until the next local `HH:MM`; returns the display time.
pub fn abrir_ventana(inbox: &str, hasta: &str, reloj: &Reloj) -> Result<String, String> {
    let (horas, minutos) = hasta
        .split_once(':')
        .and_then(|(h, m)| Some((h.parse::<i64>().ok()?, m.parse::<i64>().ok()?)))
        .filter(|(h, m)| (0..24).contains(h) && (0..60).contains(m))
        .ok_or_else(|| "needs --until HH:MM (24 h)".to_string())?;
    let fin = fin_tras(reloj.epoch, reloj.offset, horas, minutos);
    let cuerpo = serde_json::json!({
        "since": iso_de(reloj.epoch, reloj.offset),
        "until": iso_de(fin, reloj.offset),
    });
    relay_log::estado::guardar(
        &raiz_ventana(inbox),
        CLAVE_VENTANA,
        &serde_json::to_string(&cuerpo).unwrap_or_default(),
    )
    .map_err(|e| {
        format!(
            "cannot open the window at {}: {e}",
            archivo_ventana(inbox).display()
        )
    })?;
    Ok(muestra(fin, reloj.offset))
}

/// End epoch of an open window, or `None` when closed or unreadable.
pub fn ventana_hasta(inbox: &str, ahora: i64) -> Option<i64> {
    let texto = texto_ventana(inbox)?;
    let valor: serde_json::Value = serde_json::from_str(&texto).ok()?;
    let (fin, _) = parse_iso(valor.get("until")?.as_str()?)?;
    (fin > ahora).then_some(fin)
}

/// `Replacement:`/`Reemplazo:` refs of a PR body (`path::name`, no blanks).
pub fn reemplazos(cuerpo: &str) -> Vec<String> {
    cuerpo
        .lines()
        .filter_map(|linea| {
            linea
                .strip_prefix("Replacement:")
                .or_else(|| linea.strip_prefix("Reemplazo:"))
        })
        .filter_map(|resto| resto.split_whitespace().next())
        .filter_map(|token| {
            let (antes, despues) = token.split_once("::")?;
            (!antes.is_empty() && !despues.is_empty()).then(|| token.to_string())
        })
        .collect()
}

/// `(path, last)` of a `path::name` ref; `last` is the `git grep` word.
pub fn parte_ref(refer: &str) -> (String, String) {
    let (ruta, cola) = match refer.split_once("::") {
        Some((ruta, cola)) => (ruta, cola),
        None => (refer, ""),
    };
    let ultimo = cola
        .replace("::", ".")
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_string();
    (ruta.to_string(), ultimo)
}

/// `(code, tests)` Python net of a `--numstat` diff. The production half is
/// the canonical measurement (`relay_rules::files::neto_python`, the one the
/// registrar enforces); only the tests half is parsed here, mirroring
/// `away.python_net`, as no canonical Rust equivalent exists.
pub fn red_neto(numstat: &str) -> (i64, i64) {
    (
        relay_rules::files::neto_python(numstat),
        neto_pruebas(numstat),
    )
}

/// Net `.py` lines under a `tests/` path component.
fn neto_pruebas(numstat: &str) -> i64 {
    let mut neto = 0i64;
    for linea in numstat.lines() {
        let partes: Vec<&str> = linea.split('\t').collect();
        if partes.len() != 3 || !partes[2].ends_with(".py") {
            continue;
        }
        if partes[0].contains('-') || partes[1].contains('-') {
            continue;
        }
        if !partes[2].split('/').any(|p| p == "tests") {
            continue;
        }
        let (Ok(altas), Ok(bajas)) = (partes[0].parse::<i64>(), partes[1].parse::<i64>()) else {
            continue;
        };
        neto += altas - bajas;
    }
    neto
}

/// Diff paths the contract treats as tests (mirrors `pruebas_en_diff`).
fn pruebas_en_diff(diff: &str, globs: &str) -> BTreeSet<String> {
    diff.lines()
        .filter(|linea| linea.starts_with("diff --git "))
        .map(|linea| {
            let tras_a = linea.split(" a/").nth(1).unwrap_or(linea);
            tras_a.split(" b/").next().unwrap_or(tras_a).to_string()
        })
        .filter(|ruta| relay_rules::red::es_test(ruta, globs))
        .collect()
}

/// First failing condition of an away merge, or `None` when it may land.
///
/// Order matters: window, PO, branch, Python net, missing replacement,
/// replacement not at head. Every refusal names its condition.
#[allow(clippy::too_many_arguments)]
pub fn refusal(
    ventana_fin: Option<i64>,
    po: Option<&str>,
    buzon: &str,
    rama: &str,
    cuerpo: &str,
    borrados: usize,
    existe: &dyn Fn(&str) -> bool,
    red: (i64, i64),
) -> Option<String> {
    if ventana_fin.is_none() {
        return Some("away window closed: the owner merges".to_string());
    }
    let po = po.filter(|p| !p.is_empty());
    if po.is_none() || Some(buzon) != po {
        let buzon = if buzon.is_empty() {
            "no mailbox"
        } else {
            buzon
        };
        return Some(format!(
            "only the PO ({}) merges while away; this session is {buzon}",
            po.unwrap_or("no PO")
        ));
    }
    let po = po.unwrap_or("");
    if !rama.starts_with(&format!("{po}/")) {
        return Some(format!("branch is not {po}/*"));
    }
    let (codigo, pruebas) = red;
    if codigo > 0 || (pruebas > 0 && codigo >= 0) {
        return Some(format!("adds Python (code {codigo}, tests {pruebas})"));
    }
    let refs = reemplazos(cuerpo);
    if borrados > 0 && refs.is_empty() {
        return Some(format!(
            "removes {borrados} assert(s) without replacement (add «Replacement: path::test»)"
        ));
    }
    let faltan: Vec<String> = refs.iter().filter(|r| !existe(r)).cloned().collect();
    if !faltan.is_empty() {
        return Some(format!(
            "replacement not found at head: {}",
            faltan.join(", ")
        ));
    }
    None
}

/// The PR under merge: branch, head and body.
#[derive(Debug, Clone)]
pub struct Pr {
    pub rama: String,
    pub head: String,
    pub cuerpo: String,
}

/// Outside world of `merge`: `gh`, `git`, the delivery gate and the skill.
/// Tests script a double; production shells out.
pub trait Mundo {
    /// `gh pr view N --json headRefName,headRefOid,body`.
    fn ver_pr(&self, proyecto: &Path, numero: u64) -> Result<Pr, String>;
    /// `git fetch -q origin main <branch>`.
    fn traer(&self, proyecto: &Path, rama: &str) -> Result<(), String>;
    /// `git diff --numstat --no-renames origin/main...<head>`.
    fn numstat(&self, proyecto: &Path, head: &str) -> Result<String, String>;
    /// Local `origin/main`, or `None` when it does not resolve.
    fn base(&self, proyecto: &Path) -> Option<String>;
    /// Unified diff of `merge-base(base, head)..head`, or `None` on failure.
    fn diff(&self, proyecto: &Path, base: &str, head: &str) -> Option<String>;
    /// `git grep -qwF <last> <head> -- <path>`.
    fn definido(&self, proyecto: &Path, head: &str, ruta: &str, ultimo: &str) -> bool;
    /// The delivery gate over `head` (`urgente`); `Err` is the red detail.
    fn entrega(&self, proyecto: &Path, gestion: &Path, head: &str, pr: u64) -> Result<(), String>;
    /// `gh pr merge N --squash --match-head-commit <head>`.
    fn fusionar(&self, proyecto: &Path, numero: u64, head: &str) -> Result<(), String>;
    /// Best-effort fast-forward of the installed skill; the new HEAD.
    fn skill(&self) -> Option<String>;
    /// Mailbox that merges in the project: the role holding `mergear`
    /// (since 2026-11-24 the PO and the technical role are one, `tecnica`),
    /// else the PO.
    fn po_mailbox(&self, proyecto: &Path) -> String;
    /// Own mailbox of this session.
    fn buzon(&self) -> String;
    /// Local clock, gathered once.
    fn reloj(&self) -> Reloj;
}

/// Production [`Mundo`]: real `gh`, `git`, gate and skill checkout.
pub struct MundoReal;

fn gh(proyecto: &Path, args: &[&str]) -> Result<String, String> {
    let salida = std::process::Command::new("gh")
        .current_dir(proyecto)
        .args(args)
        .output()
        .map_err(|e| format!("cannot run gh: {e}"))?;
    if !salida.status.success() {
        return Err(String::from_utf8_lossy(&salida.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&salida.stdout).trim().to_string())
}

impl Mundo for MundoReal {
    fn ver_pr(&self, proyecto: &Path, numero: u64) -> Result<Pr, String> {
        let texto = gh(
            proyecto,
            &[
                "pr",
                "view",
                &numero.to_string(),
                "--json",
                "headRefName,headRefOid,body",
            ],
        )?;
        let valor: serde_json::Value =
            serde_json::from_str(&texto).map_err(|e| format!("gh pr view is not JSON: {e}"))?;
        let rama = valor
            .get("headRefName")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let head = valor
            .get("headRefOid")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if rama.is_empty() || head.is_empty() {
            return Err("gh pr view hides the branch or the head".to_string());
        }
        Ok(Pr {
            rama,
            head,
            cuerpo: valor
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        })
    }

    fn traer(&self, proyecto: &Path, rama: &str) -> Result<(), String> {
        relay_git::arbol::GitCli
            .correr(proyecto, &["fetch", "-q", "origin", "main", rama])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn numstat(&self, proyecto: &Path, head: &str) -> Result<String, String> {
        relay_git::arbol::GitCli
            .correr(
                proyecto,
                &[
                    "diff",
                    "--numstat",
                    "--no-renames",
                    &format!("origin/main...{head}"),
                ],
            )
            .map_err(|e| e.to_string())
    }

    fn base(&self, proyecto: &Path) -> Option<String> {
        relay_git::arbol::GitCli
            .correr(proyecto, &["rev-parse", "--verify", "origin/main"])
            .ok()
            .filter(|base| !base.is_empty())
    }

    fn diff(&self, proyecto: &Path, base: &str, head: &str) -> Option<String> {
        let neto = relay_git::arbol::GitCli
            .correr(proyecto, &["merge-base", base, head])
            .ok()?;
        relay_git::arbol::GitCli
            .correr(proyecto, &["diff", "--unified=3", &neto, head, "--"])
            .ok()
    }

    fn definido(&self, proyecto: &Path, head: &str, ruta: &str, ultimo: &str) -> bool {
        !ruta.is_empty()
            && !ultimo.is_empty()
            && relay_git::arbol::GitCli
                .correr(proyecto, &["grep", "-qwF", ultimo, head, "--", ruta])
                .is_ok()
    }

    fn entrega(&self, proyecto: &Path, gestion: &Path, head: &str, pr: u64) -> Result<(), String> {
        let req = relay_gate::delivery::Request {
            project: proyecto.to_path_buf(),
            gestion: gestion.to_path_buf(),
            head: head.to_string(),
            base: None,
            ticket: None,
            pr: Some(pr),
            gate_base: None,
            class: "urgente".to_string(),
            wait_s: 0.0,
            sha_dev: None,
        };
        let tool = crate::raiz::raiz_repo().unwrap_or_else(|| proyecto.to_path_buf());
        match relay_gate::delivery::deliver(&req, &relay_git::arbol::GitCli, &tool) {
            Err(e) => Err(e.to_string()),
            Ok(reporte) => match reporte.outcome {
                relay_gate::delivery::Outcome::Ok => Ok(()),
                relay_gate::delivery::Outcome::Red { detail, .. }
                | relay_gate::delivery::Outcome::Timeout { detail }
                | relay_gate::delivery::Outcome::NoResults { detail } => Err(detail),
            },
        }
    }

    fn fusionar(&self, proyecto: &Path, numero: u64, head: &str) -> Result<(), String> {
        gh(
            proyecto,
            &[
                "pr",
                "merge",
                &numero.to_string(),
                "--squash",
                "--match-head-commit",
                head,
            ],
        )
        .map(|_| ())
    }

    fn skill(&self) -> Option<String> {
        let dir = match Sistema.var("SCRUM_SKILL") {
            Some(var) if !var.trim().is_empty() => PathBuf::from(var.trim()),
            _ => PathBuf::from(Sistema.var("HOME").unwrap_or_default())
                .join(".agents")
                .join("skills")
                .join("scrum-kanban-agents"),
        };
        if !dir.join(".git").exists() {
            return None;
        }
        let git = |args: &[&str]| {
            std::process::Command::new("git")
                .current_dir(&dir)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        git(&["fetch", "-q", "origin"])?;
        if !git(&["status", "--porcelain"])?.is_empty() {
            return None;
        }
        git(&["merge", "--ff-only", "-q", "origin/main"])?;
        git(&["rev-parse", "HEAD"]).filter(|head| !head.is_empty())
    }

    fn po_mailbox(&self, proyecto: &Path) -> String {
        relay_config::po_con_accion(proyecto, "mergear")
    }

    fn buzon(&self) -> String {
        Sistema.var("AGENT_RELAY_BUZON").unwrap_or_default()
    }

    fn reloj(&self) -> Reloj {
        reloj_real()
    }
}

/// Merges PR `numero` of `proyecto` while the away window over `inbox` is
/// open; returns the process exit code.
pub fn merge_con(mundo: &dyn Mundo, inbox: &str, numero: u64, proyecto: &Path) -> i32 {
    let pr = match mundo.ver_pr(proyecto, numero) {
        Ok(pr) => pr,
        Err(e) => {
            eprintln!("away merge #{numero}: error: {e}");
            return 1;
        }
    };
    if let Err(e) = mundo.traer(proyecto, &pr.rama) {
        eprintln!("away merge #{numero}: error: {e}");
        return 1;
    }
    let numstat = match mundo.numstat(proyecto, &pr.head) {
        Ok(numstat) => numstat,
        Err(e) => {
            eprintln!("away merge #{numero}: error: {e}");
            return 1;
        }
    };
    let globs = relay_config::leer(proyecto)
        .ok()
        .and_then(|cfg| cfg.tests_glob)
        .unwrap_or_else(|| relay_rules::red::TESTS_GLOB_DEFAULT.to_string());
    let borrados = mundo
        .base(proyecto)
        .and_then(|base| mundo.diff(proyecto, &base, &pr.head))
        .map(|diff| {
            let pruebas = pruebas_en_diff(&diff, &globs);
            relay_gate::candados::borrados_en_diff(&diff, &pr.head, &pruebas).len()
        })
        .unwrap_or(0);
    let reloj = mundo.reloj();
    let motivo = refusal(
        ventana_hasta(inbox, reloj.epoch),
        Some(mundo.po_mailbox(proyecto).as_str()),
        mundo.buzon().trim(),
        &pr.rama,
        &pr.cuerpo,
        borrados,
        &|refer| {
            let (ruta, ultimo) = parte_ref(refer);
            mundo.definido(proyecto, &pr.head, &ruta, &ultimo)
        },
        red_neto(&numstat),
    );
    let motivo = match motivo {
        None => {
            let gestion = relay_config::gestion_de_args(None, proyecto);
            match mundo.entrega(proyecto, &gestion, &pr.head, numero) {
                Ok(()) => None,
                Err(detalle) => Some(format!("the test selection is red: {detalle}")),
            }
        }
        Some(motivo) => Some(motivo),
    };
    if let Some(motivo) = motivo {
        eprintln!("away merge #{numero}: refused: {motivo}");
        return 1;
    }
    if let Err(e) = mundo.fusionar(proyecto, numero, &pr.head) {
        eprintln!("away merge #{numero}: error: {e}");
        return 1;
    }
    println!(
        "skill: {}",
        mundo.skill().as_deref().unwrap_or("not advanced")
    );
    let dir = PathBuf::from(inbox)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let reporte = dir.join("observabilidad").join("AWAY.md");
    if let Some(padre) = reporte.parent() {
        if let Err(e) = std::fs::create_dir_all(padre) {
            eprintln!("away merge #{numero}: error: {e}");
            return 1;
        }
    }
    let head12 = pr.head.get(..12).unwrap_or(&pr.head);
    let linea = format!(
        "- {} #{numero} {} {head12}: merged by the PO while away (delivery gate green)\n",
        muestra(reloj.epoch, reloj.offset),
        pr.rama,
    );
    let previo = std::fs::read_to_string(&reporte).unwrap_or_default();
    if let Err(e) = std::fs::write(&reporte, format!("{previo}{linea}")) {
        eprintln!("away merge #{numero}: error: {e}");
        return 1;
    }
    println!("away merge #{numero}: merged {head12}");
    0
}

/// Runs the subcommand; returns the process exit code.
pub fn run(args: &[String]) -> i32 {
    let accion = args.first().map(String::as_str).unwrap_or("");
    if !["on", "off", "status", "merge"].contains(&accion) {
        eprintln!("{USO}");
        return 2;
    }
    let Some(inbox) = args.get(1).cloned() else {
        eprintln!("{USO}");
        return 2;
    };
    match accion {
        "on" => {
            let Some(hasta) = opcion(args, "--until") else {
                eprintln!("{USO}");
                return 2;
            };
            let reloj = reloj_real();
            match abrir_ventana(&inbox, &hasta, &reloj) {
                Ok(fin) => {
                    println!("away window open until {fin}");
                    0
                }
                Err(e) => {
                    eprintln!("away: {e}");
                    1
                }
            }
        }
        "off" => {
            if let Err(e) = relay_log::estado::borrar(&raiz_ventana(&inbox), CLAVE_VENTANA) {
                eprintln!("away: cannot close the window: {e}");
                return 1;
            }
            // The frozen pre-cut file must not resurrect the window.
            if let Err(e) = std::fs::remove_file(archivo_ventana(&inbox)) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    eprintln!("away: cannot close the window: {e}");
                    return 1;
                }
            }
            println!("away window closed");
            0
        }
        "status" => {
            let ahora = reloj_real().epoch;
            let abierto = texto_ventana(&inbox)
                .and_then(|texto| serde_json::from_str::<serde_json::Value>(&texto).ok())
                .and_then(|valor| valor.get("until")?.as_str().map(str::to_string))
                .and_then(|hasta| parse_iso(&hasta))
                .filter(|(fin, _)| *fin > ahora);
            match abierto {
                Some((fin, offset)) => {
                    println!("away window open until {}", muestra(fin, offset));
                }
                None => {
                    println!("away window closed");
                }
            }
            0
        }
        _ => {
            let Some(pr) = opcion(args, "--pr") else {
                eprintln!("{USO}");
                return 2;
            };
            let numero: u64 = match pr.parse() {
                Ok(numero) => numero,
                Err(_) => {
                    eprintln!("{USO}");
                    return 2;
                }
            };
            let proyecto = opcion(args, "--project")
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
            merge_con(&MundoReal, &inbox, numero, &proyecto)
        }
    }
}

#[cfg(test)]
#[path = "away_pruebas.rs"]
mod pruebas;
