//! `relay away on|off|status|merge`: the owner-away window.
//!
//! While the window is open the PO lands an urgent fix alone: `on <inbox>
//! --until HH:MM` opens it (owner only; the shell guard keeps blocking
//! `away on` for agents, untouched), `off` closes it, `status` prints it,
//! and `merge <inbox> --pr N` queues a `<po>/*` PR without the owner only
//! while the window is open and every check passes. The queue is the one
//! path to main: it fuses main into the PR, runs the full suite and pushes,
//! like any merge; the window's checks stand in for a request and its
//! signature. Fail-closed: each refusal names the first condition that
//! failed.
//!
//! The production-Python net reuses the canonical measurement
//! (`relay_rules::files::neto_python`, the same one the registrar enforces);
//! only the tests half is parsed here, as no canonical Rust equivalent
//! exists. Times are local wall clock gathered once from `date`; every
//! pure piece takes the clock as a parameter, so tests inject it.
//! `merge` runs behind the [`Mundo`] seam: production shells out to
//! `gh`/`git` and writes the queue, tests script a double.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::args::tomar;
use relay_core::entorno::{Entorno, Sistema};
use relay_git::arbol::Git;

const USO: &str =
    "usage: relay away on|off|status|merge <inbox> [--until HH:MM] [--pr N] [--project PATH]";

/// Local clock reading: epoch seconds plus the local UTC offset in seconds.
#[derive(Debug, Clone, Copy)]
pub struct Reloj {
    pub epoch: i64,
    pub offset: i32,
}

/// The real local clock, gathered once from `date` (UTC fallback).
fn reloj_real() -> Reloj {
    if let Some((epoch, offset)) = parse_iso(&relay_core::tiempo::ahora_iso()) {
        return Reloj { epoch, offset };
    }
    Reloj {
        epoch: relay_core::entorno::epoch_now() as i64,
        offset: 0,
    }
}

/// `(epoch, offset)` of `YYYY-MM-DDTHH:MM:SS+HH:MM` (or `Z`); `None` is junk.
pub fn parse_iso(texto: &str) -> Option<(i64, i32)> {
    let epoch = relay_core::reloj::epoch_of(texto)?;
    let offset = if texto.ends_with('Z') {
        0
    } else {
        let zona = texto.get(texto.len().checked_sub(6)?..)?;
        let signo = match zona.as_bytes().first() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return None,
        };
        let (horas, minutos) = zona[1..].split_once(':')?;
        signo * (horas.parse::<i32>().ok()? * 3600 + minutos.parse::<i32>().ok()? * 60)
    };
    Some((epoch as i64, offset))
}

/// `YYYY-MM-DDTHH:MM:SS+HH:MM` of an epoch rendered at its opening offset.
pub fn iso_de(epoch: i64, offset: i32) -> String {
    let local = (epoch + i64::from(offset)).max(0);
    let base = relay_core::tiempo::instante_de(local as f64);
    let signo = if offset < 0 { '-' } else { '+' };
    let magnitud = offset.abs();
    format!(
        "{}{signo}{:02}:{:02}",
        base.strip_suffix('Z').unwrap_or(&base),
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
    let pared = reloj.epoch + i64::from(reloj.offset);
    let mut fin =
        pared.div_euclid(86_400) * 86_400 + horas * 3600 + minutos * 60 - i64::from(reloj.offset);
    if fin <= reloj.epoch {
        fin += 86_400;
    }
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
/// registrar enforces); only the tests half is parsed here, as no canonical
/// Rust equivalent exists.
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

/// Diff paths the contract treats as tests.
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

/// Outside world of `merge`: `gh`, `git` and the gate queue.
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
    /// Queue PR `numero` at `head` in the gate queue of `inbox`'s gestion,
    /// the one path to main; `Ok` is the queued row id.
    /// `candados` is the authorization of the removed asserts this merge
    /// already checked (each one has a `Replacement:` at head): it is sealed
    /// on the PR's receipts, the fact the drainer reads.
    fn encolar(
        &self,
        proyecto: &Path,
        inbox: &Path,
        numero: u64,
        head: &str,
        candados: Option<&str>,
    ) -> Result<String, String>;
    /// Mailbox that merges in the project: the role holding `mergear`
    /// (since 2026-11-24 the PO and the technical role are one, `tecnica`),
    /// else the PO.
    fn po_mailbox(&self, proyecto: &Path) -> String;
    /// Own mailbox of this session.
    fn buzon(&self) -> String;
    /// Local clock, gathered once.
    fn reloj(&self) -> Reloj;
}

/// Production [`Mundo`]: real `gh`, `git` and gate queue.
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
        let neto = relay_git::base_de_trabajo(&relay_git::arbol::GitCli, proyecto, base, head)?;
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

    fn encolar(
        &self,
        proyecto: &Path,
        inbox: &Path,
        numero: u64,
        head: &str,
        candados: Option<&str>,
    ) -> Result<String, String> {
        let gestion = relay_config::gestion_de_args(None, proyecto);
        let relay = relay_core::entorno::exe_actual().unwrap_or_else(|| PathBuf::from("relay"));
        let po = self.po_mailbox(proyecto);
        // CANDADOS-OK-PERDIDO: the authorization is a fact of the head, sealed
        // on the PR's receipts by the one writer before the row exists.
        if let Some(motivo) = candados.filter(|m| !m.trim().is_empty()) {
            relay_engine::sello_candados::sellar(
                inbox,
                numero,
                head,
                motivo,
                None,
                Some(&po),
                "away",
            )?;
        }
        relay_engine_entrega::merge_encolar::encolar_away(
            proyecto, inbox, &gestion, numero, head, &po, &relay,
        )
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
    if let Some(motivo) = motivo {
        eprintln!("away merge #{numero}: refused: {motivo}");
        return 1;
    }
    // The refusal above already proved every removed assert has its
    // replacement at head: that check is the authorization, sealed so the
    // drainer does not refuse the same merge for a missing `candados_ok`.
    let candados = (borrados > 0).then(|| {
        format!(
            "away: {borrados} assert(s) removed, replaced by {}",
            reemplazos(&pr.cuerpo).join(", ")
        )
    });
    let fila = match mundo.encolar(
        proyecto,
        Path::new(inbox),
        numero,
        &pr.head,
        candados.as_deref(),
    ) {
        Ok(fila) => fila,
        Err(e) => {
            eprintln!("away merge #{numero}: error: {e}");
            return 1;
        }
    };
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
        "- {} #{numero} {} {head12}: queued by the PO while away as gate row {fila}\n",
        muestra(reloj.epoch, reloj.offset),
        pr.rama,
    );
    let previo = std::fs::read_to_string(&reporte).unwrap_or_default();
    if let Err(e) = std::fs::write(&reporte, format!("{previo}{linea}")) {
        eprintln!("away merge #{numero}: error: {e}");
        return 1;
    }
    println!("away merge #{numero}: queued {head12} as gate row {fila}");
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
            let Some(hasta) = tomar(args, "--until") else {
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
            let Some(pr) = tomar(args, "--pr") else {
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
            let proyecto = tomar(args, "--project")
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
            merge_con(&MundoReal, &inbox, numero, &proyecto)
        }
    }
}

#[cfg(test)]
#[path = "away_pruebas.rs"]
mod pruebas;
