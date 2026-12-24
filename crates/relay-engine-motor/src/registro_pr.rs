//! Phase 1 of `registrar-pr` (RUST-66 B): ports `register.register_pr`.
//! Observes the PR, rejects what cannot be registered (other request,
//! parts, freeze, tree checks, conflict) and hands the photo to phase 2
//! (`registro_completar`).
//! No suite runs here: `mergear` runs it over the merged tree.

use crate::motor_real::Objetivo;
use crate::pr_unica::exigir_unica_cabeza;
use crate::registro_completar::{ajenos, completar, Completar};
use relay_avisos::envio::Entorno;
use relay_core::json::texto;
use relay_core::GitHub;
use relay_engine::merge_previo::previa_fusion;
use relay_engine_base::lanzamiento::entrada;
use relay_engine_servicio::checks_registro::{self, Contexto, Huerfano, PrevioVerde};
use relay_engine_servicio::registro_git::traer_revision;
use relay_engine_servicio::registro_preview::{commit, observar};
use relay_git::arbol::Git;
use relay_request::recibo_escritor::{self, Cambio};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// `register.MOTIVO_SHA_REVISADO`.
pub const MOTIVO_SHA_REVISADO: &str = "el SHA revisado no corresponde al head real del PR";

/// What `registrar-pr` receives.
pub struct Registro<'a> {
    pub root: &'a Path,
    pub request_id: &'a str,
    pub pr: u64,
    pub sha: &'a str,
    pub sin_rojo: Option<&'a str>,
    pub candados_ok: Option<&'a str>,
    /// `(mailbox, harness, session)` of the registering process, if known.
    pub firma: Option<(&'a str, &'a str, &'a str)>,
    pub cupo: Value,
    /// Free-disk measurement the tree checks read: production passes
    /// [`relay_gate::tree::Disco::Maquina`]; tests inject `Fija`, so no
    /// test reads the host disk (GATE-DISCO-AISLADO).
    pub disco: relay_gate::tree::Disco,
    pub git: &'a dyn Git,
    pub forja: &'a mut dyn GitHub,
    pub relay: &'a Path,
    pub entorno: &'a dyn Entorno,
}

fn no_vacio(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

fn leer_recibo(root: &Path, id: &str) -> Result<Value, String> {
    relay_core::ids::PedidoId::nuevo(id).map_err(|e| format!("id inválido ({e})"))?;
    relay_engine_base::receipt_base::show(root, id)
        .ok_or_else(|| format!("sin recibo legible para {id}"))
}

fn escribir(root: &Path, id: &str, datos: Map<String, Value>) -> Result<Value, String> {
    let cambio = Cambio {
        datos,
        ..Cambio::default()
    };
    recibo_escritor::actualizar(root, id, &cambio, "registrar-pr")
}

fn firma_json(f: (&str, &str, &str)) -> Value {
    json!({"buzon": f.0, "harness": f.1, "sesion": f.2})
}

/// A held per-pedido registration lock: the file lives in the inbox root
/// and its lock dies with this process, so a crashed run never blocks the
/// next one.
#[derive(Debug)]
pub struct PedidoLock {
    _file: std::fs::File,
}

/// Takes the registration lock of `id` without waiting. Two `registrar-pr`
/// of the same pedido never run together: the second one reports that the
/// first is still in course and does no work. Different pedidos lock
/// different files and proceed in parallel.
pub fn pedido_lock(root: &Path, id: &str) -> Result<PedidoLock, String> {
    let safe: String = id
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = root.join(format!(".registrar-pr-{safe}.lock"));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|e| format!("registrar-pr: cannot lock {id} ({e})"))?;
    match relay_core::fs::try_acquire(&file) {
        Ok(()) => Ok(PedidoLock { _file: file }),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Err(format!(
            "registrar-pr for {id} already in course: another registrar-pr holds the pedido lock"
        )),
        Err(e) => Err(format!("registrar-pr: cannot lock {id} ({e})")),
    }
}

/// PR-UNICA-POR-CABEZA for a request PR (`open_pr.exigir_unica`).
fn unica(r: &mut Registro<'_>, entry: &Value, recibos: &[(String, Value)]) -> Result<(), String> {
    let project = texto(entry, "project");
    let (_, pulls) = relay_git::abiertas(&*r.forja, project).map_err(|e| e.to_string())?;
    let entradas: BTreeMap<String, Value> = relay_log::launches_at(r.root)
        .into_iter()
        .map(|e| (texto(&e, "id").to_string(), e))
        .collect();
    let ticket = Some(texto(entry, "ticket"))
        .filter(|t| !t.is_empty())
        .unwrap_or(r.request_id);
    let pedidos = [(
        r.request_id.to_string(),
        ticket.to_string(),
        r.sha.to_string(),
    )];
    let o = Objetivo {
        proyecto: project,
        rama: texto(entry, "branch"),
        nombre: r.request_id,
        sha: r.sha,
        pedidos: &pedidos,
    };
    exigir_unica_cabeza(r.root, &o, &pulls, recibos, &entradas, Some(r.pr)).map_err(|f| match f {
        relay_engine::avanzar::Falla::Error(m)
        | relay_engine::avanzar::Falla::Espera { motivo: m, .. } => m,
    })
}

/// The green result `entregar` already left for the mcview diff over
/// this same tree, when it left one. `entregar` runs that diff over the
/// delivered commit in the dev worktree and leaves the output in the
/// ticket report (`## Diff contra main`), next to the delivered SHA it
/// stamps there: both together name the tree it measured, and a
/// fail-open line (`Diff no revisado: …`) names a run that produced no
/// result. The section starts with `DIFF vs <sha>`: that base must be
/// the work base recomputed here over this tree, and the body must
/// carry the orphan block `entregar` appended past the cut
/// (`mapa::huerfanos_del_cuerpo`). No report, another SHA, a missing,
/// fail-open or other-base section, a missing orphan datum, or a tree
/// with no declared checks answers `None` — and the checks run.
/// (`checks_registro::exigir` still proves tree, base and list itself.)
fn previo_de_entrega(
    r: &Registro<'_>,
    entry: &Value,
    project: &Path,
    head: &str,
    main: &str,
) -> Option<PrevioVerde> {
    let reporte = relay_engine_servicio::decisiones_entrega::ruta_reporte(entry)?;
    let texto = std::fs::read_to_string(&reporte).ok()?;
    let corto = texto
        .lines()
        .find_map(|l| l.strip_prefix("**SHA entregado:** `"))
        .and_then(|resto| resto.split('`').next())?;
    if corto.len() < 7 || !head.starts_with(corto) {
        return None;
    }
    let seccion = texto
        .split(relay_engine_lanzador::mapa::SECCION_DIFF)
        .nth(1)?;
    let cuerpo = seccion.split("\n## ").next().unwrap_or_default().trim();
    if cuerpo.is_empty() || cuerpo.starts_with(relay_engine_lanzador::mapa::DIFF_SIN_REVISAR) {
        return None;
    }
    let base_seccion = cuerpo
        .lines()
        .next()?
        .trim_start()
        .strip_prefix("DIFF vs ")?
        .split_whitespace()
        .next()?;
    if base_seccion.len() < 7 || !base_seccion.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let base = relay_git::base_de_trabajo(r.git, project, main, head)?;
    if base != base_seccion && !base.starts_with(base_seccion) {
        return None;
    }
    let marcas = relay_engine_lanzador::mapa::huerfanos_del_cuerpo(cuerpo)?;
    let checks = checks_registro::declarados(project, r.git, head);
    if checks.is_empty() {
        return None;
    }
    Some(PrevioVerde {
        arbol: head.to_string(),
        base,
        checks,
        verde: true,
        huerfanos: Some(
            marcas
                .into_iter()
                .map(|(nombre, archivo)| Huerfano { nombre, archivo })
                .collect(),
        ),
    })
}

/// Phase 1; answers the receipt as phase 2 wrote it.
pub fn registrar(r: &mut Registro<'_>) -> Result<Value, String> {
    let (root, id, pr) = (r.root, r.request_id, r.pr);
    // One registration per pedido at a time: the guard lives until this
    // returns, so the second of two concurrent runs exits here, before any
    // work.
    let _pedido_lock = pedido_lock(root, id)?;
    let entry = entrada(root, id, r.git)?;
    let mut data = leer_recibo(root, id)?;
    if let Some(otro) = ajenos(root, id, pr, &entry, r.git)?.first() {
        return Err(format!(
            "PR #{pr} ya lo registra el pedido {otro}; descarta uno de los dos"
        ));
    }
    // One read of the receipts for both the PR-uniqueness check and the
    // push lease: the same documents, never a second enumeration.
    let recibos: Vec<(String, Value)> = relay_log::receipts_with_path_at(root)
        .into_iter()
        .map(|(id, _, d)| (id, d))
        .collect();
    unica(r, &entry, &recibos)?;
    let project = Path::new(texto(&entry, "project"));
    let mut observado = observar(&entry, &data, pr, r.git, &*r.forja)?;
    let mut head = observado
        .get("pr_head")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let sha = commit(r.git, project, r.sha)?;
    if sha != head {
        // HEAD-UN-DUENO (D4): the registration owns the PR head too. It
        // pushes the reviewed commit to the PR branch through the engine's
        // single push (`empujar_rama`, lease included) instead of asking the
        // PM to push by hand after a retry reused the PR. A sha that would
        // rewind the branch is never pushed: the PR head must be part of the
        // reviewed commit's history.
        if relay_git::ancestro(r.git, project, &sha, &head).unwrap_or(false) {
            return Err(MOTIVO_SHA_REVISADO.to_string());
        }
        let rama = observado
            .get("pr_branch")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let proyecto = project.to_string_lossy();
        crate::motor_real::empujar_rama(&proyecto, &rama, &sha, root, id, &recibos).map_err(
            |f| match f {
                relay_engine::avanzar::Falla::Error(m)
                | relay_engine::avanzar::Falla::Espera { motivo: m, .. } => m,
            },
        )?;
        head = sha;
        observado.insert("pr_head".into(), json!(head));
    }
    let ticket = texto(&entry, "ticket");
    let gestion_entry = Path::new(texto(&entry, "gestion"));
    if !ticket.is_empty() {
        let titulo = texto(&Value::Object(observado.clone()), "pr_title").to_string();
        if let Some(cal) = relay_rules::trailer::declara_parte(&titulo, ticket) {
            if relay_engine::proyeccion::tickets::partes_de(gestion_entry, ticket).len() < 2 {
                return Err(format!(
                    "registrar-pr no registra el PR #{pr}: el título declara una parte («{cal}») y \
                     el ticket {ticket} no tiene ## Partes; agrega ## Partes al ticket con una \
                     viñeta por parte (references/file-mode.md) o quita el calificativo del \
                     título; no se corre el gate"
                ));
            }
        }
    }
    observado.remove("pr_title");
    // MAQUINA-CONTRATO-C: the pedido ticket's report must carry a valid
    // `## Transiciones` section — but only when the launch's project opted
    // in (`relay_config::project_requires_transitions`, the one opt-in
    // reader shared with the gate; off by default, so a foreign project
    // registers unchecked). The pure check lives in
    // `relay_core::maquina::report_transitions` (same one the gate calls);
    // `validacion` only renders the Spanish reason. A ticket with no file
    // in the gestion has no locatable report and keeps the old behavior
    // (same precedent as `delivery_check::report_of`).
    // REPORTE-SECCIONES-GENERADAS: opting in is necessary but not enough —
    // the section is only demanded when this PR's diff touches the
    // state-machine files, the same narrowing `entregar` and the gate
    // apply. A diff that cannot be read here (no `origin/main` yet)
    // stays fail-closed: demanded, as before.
    let exige_transiciones = relay_config::project_requires_transitions(project)
        && match r.git.correr(
            project,
            &["diff", "--name-only", &format!("origin/main...{head}")],
        ) {
            Ok(salida) => {
                let archivos: Vec<String> = salida
                    .lines()
                    .filter(|l| !l.is_empty())
                    .map(str::to_string)
                    .collect();
                relay_core::maquina::toca_maquina(&archivos)
            }
            Err(_) => true,
        };
    if exige_transiciones {
        if let Some(report) = relay_engine_servicio::decisiones_entrega::ruta_reporte(&entry) {
            let shown = report.display();
            let text = std::fs::read_to_string(&report).map_err(|e| {
                format!(
                    "registrar-pr no registra el PR #{pr}: falta el reporte {shown} \
                     del pedido {id} (con su sección `## Transiciones`): {e}; \
                     no se corre el gate"
                )
            })?;
            // La verdad para este commit es su propio `docs/MAQUINA.md`:
            // si el árbol validado lo trae, el reporte se valida contra él;
            // si no lo trae, contra el catálogo compilado. Un `MAQUINA.md`
            // imposible de parsear falla cerrado en la validación.
            let maquina = relay_git::arbol::maquina_del_commit(r.git, project, &head);
            relay_request::register_pr::validacion::require_report_transitions(
                &text,
                maquina.as_deref(),
            )
            .map_err(|e| {
                format!(
                    "registrar-pr no registra el PR #{pr}: el reporte {shown} del \
                     pedido {id}: {e}; no se corre el gate"
                )
            })?;
        }
    }
    r.git
        .correr(project, &["fetch", "origin", "main"])
        .map_err(|e| e.to_string())?;
    traer_revision(r.git, project, pr, &head)?;
    let main = r
        .git
        .correr(project, &["rev-parse", "origin/main"])
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();
    let via = format!("--pedido {id}");
    let rango = format!("{main}...{head}");
    let diff = r
        .git
        .correr(project, &["diff", "--name-only", "--no-renames", &rango])
        .map_err(|e| e.to_string())?;
    let archivos: BTreeSet<String> = diff
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    if !ticket.is_empty() && !gestion_entry.as_os_str().is_empty() {
        let reglas = relay_engine_base::contexto::congelamientos(gestion_entry);
        if let Some(motivo) = relay_engine_base::contexto::congelado(&reglas, &archivos, ticket) {
            return Err(format!(
                "registrar-pr no registra el PR #{pr}: {motivo}; espera a que caduque el \
                 congelamiento o pide al PO que lo libere; no se corre el gate"
            ));
        }
    }
    observado.insert("archivos_diff".into(), json!(archivos));
    if let Some(motivo) = no_vacio(r.candados_ok) {
        let firma_val = r.firma.map(firma_json);
        let fijado = Some(head.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| data.get("pr_head").and_then(Value::as_str));
        if let Some(c) = relay_engine_base::firma_ops::candados_stamp(
            motivo,
            fijado,
            firma_val.as_ref().and_then(Value::as_object),
        ) {
            data = escribir(root, id, c)?;
        }
    }
    let contexto = Contexto {
        base: &main,
        head: &head,
        inbox: root,
        candados_ok: r.candados_ok,
        disco: r.disco,
        previo: previo_de_entrega(r, &entry, project, &head, &main),
    };
    checks_registro::exigir(project, r.git, &contexto)
        .map_err(|e| format!("registrar-pr no registra el PR #{pr}: {e}"))?;
    let al_dia = relay_git::ancestro_verified(r.git, project, &main, &head)?;
    let mut fusion_sembrada = None;
    if !al_dia {
        let (limpia, conflicto) = previa_fusion(r.git, project, &main, &head)?;
        if !limpia {
            let lista = if conflicto.is_empty() {
                "sin archivos listados".to_string()
            } else {
                conflicto.join(", ")
            };
            return Err(format!(
                "registrar-pr no registra el PR #{pr}: atrasa origin/main con conflicto en \
                 ({lista}). Resuélvelo en la línea y repite con `relay registrar-pr {} {via} \
                 --pr {pr} --sha <nuevo-head>`; no se corre el gate",
                root.display()
            ));
        }
        // The fusion commit the merge precheck would judge: built once here
        // so the precheck does not repeat it while head and main hold.
        fusion_sembrada =
            relay_git::fusion::fusion_temporal(r.git, project, &main, &head, pr, None)
                .ok()
                .map(|(_, commit)| commit.to_string());
    }
    // One precheck per PR: the delay already checked is a fact the merge
    // precheck reuses (PRECHEQUEO-UNICO).
    relay_engine::merge_previo::sembrar_atraso(
        root,
        pr,
        &head,
        &main,
        al_dia,
        fusion_sembrada.as_deref(),
    );
    // Owner 2026-12-08: the red-without-fix check is retired (the gate only
    // guarantees a merge does not break main). A `--sin-rojo` reason is kept
    // as a note on the registration.
    let excepcion = no_vacio(r.sin_rojo).map(str::to_string);
    let repo = project.to_string_lossy();
    // The one kept second read of `pulls/<n>`: the tree checks above can
    // take a while (mcview over a wide diff), and the PR head may move
    // meanwhile. Re-reading now lets phase 2 refuse a registration
    // judged over a head the PR no longer has, instead of recording it.
    let reciente = relay_git::identidad(&*r.forja, &repo, pr, false).map_err(|e| e.to_string())?;
    let asentado = completar(&Completar {
        root,
        request_id: id,
        pr,
        observado: &observado,
        data: &data,
        reciente_head: reciente.head.as_str(),
        base: Some(&main),
        cupo: r.cupo.clone(),
        excepcion: excepcion.as_deref(),
        git: r.git,
        forja: &*r.forja,
        relay: r.relay,
        entorno: r.entorno,
    })?;
    // RONDA-POR-HEAD: the reviewer round is the engine's effect of the new
    // head (`PrAbierta`), not a step of this command.
    Ok(asentado)
}
