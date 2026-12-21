//! Merge alarms (RUST-66 B): ports `alarma_infra_interrumpida` and
//! `alarma_merge_rojo` from `scripts/worktree/approvals.py`. One short notice
//! per red PR (keyed `PR n · head · text` in the mailbox key store, no
//! detail): a newer notice replaces the unread previous one, and the merge
//! retires the reds.
//! A red main already has waits (same main) or goes back to the queue
//! without asking anyone. Git and attribution come in through [`Mundo`].

use relay_avisos::envio::{self, Entorno, Envio};
use relay_gate::cola::Entrada;
use relay_gate::{atribucion, cola_io, cola_reintento};
use relay_notify::mailbox::Mailbox;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// What an alarm needs from outside: routing, git and attribution.
pub trait Mundo {
    fn entorno(&self) -> &dyn Entorno;
    /// Gestion root of the row's project.
    fn gestion(&self, p: &Entrada) -> PathBuf;
    /// `(veredicto, razón, base)` of the named tests over the gate base.
    fn atribuir(&self, p: &Entrada, tests: &[String]) -> (String, String, String);
    /// Current main sha of the project, if it reads.
    fn main_actual(&self, p: &Entrada) -> Option<String>;
    /// Wake the queue drainer after a row changed.
    fn despertar_cola(&self, gestion: &Path);
    fn epoch_and_stamp(&self) -> (f64, String);
}

fn resto<'a>(p: &'a Entrada, k: &str) -> Option<&'a str> {
    p.resto
        .get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn head_de(p: &Entrada) -> String {
    p.head
        .clone()
        .filter(|h| !h.is_empty())
        .or_else(|| p.sha.clone().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "head sin fijar".to_string())
}

/// `ruteo.hecho_merge` per PR and head, without the detail: two reds of the
/// same PR share the object even when the failing tests change, so the
/// newer notice replaces the unread previous one (AVISO-MERGE-CORTO).
fn clave(pr: Option<u64>, head: &str) -> (String, String) {
    let objeto = pr.map_or_else(|| "PR None".to_string(), |n| format!("PR {n}"));
    (objeto, head.to_string())
}

/// Classes a merge alarm sends under: its notices are found again by them
/// in the mailbox key store (`merge` is the infrastructure fact,
/// `merge-rojo` the red notices shared by their authorization and technical
/// copies).
const CLASES_ROJO: [&str; 4] = ["autorizacion", "tecnico", "merge", "merge-rojo"];

/// Fact class of a red merge notice: one row per PR, head and mailbox,
/// shared by the authorization and technical copies of one rejection.
const HECHO_ROJO: &str = "merge-rojo";

/// Key head of one red text on `head`: a text already said on this head
/// is never resent; a new text on it is a new notice.
fn head_dicho(head: &str, plano: &str) -> String {
    format!("{head} ~ {plano}")
}

fn llano(texto: &str) -> String {
    texto.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Previous red notices of this PR (any head: the PR merged retires them
/// all, and a newer red supersedes the previous one).
fn previas(root: &Path, objeto: &str) -> Vec<envio::Enviado> {
    CLASES_ROJO
        .iter()
        .flat_map(|k| envio::enviados(root, k, objeto))
        .collect()
}

/// Whether this red text already went out on `head`.
fn dicho(root: &Path, objeto: &str, head: &str, plano: &str) -> bool {
    let clave = head_dicho(head, plano);
    previas(root, objeto).iter().any(|f| f.head == clave)
}

/// Where a red notice points the reader: the log of the run when the
/// row carries one (`log`), else the log the gate book row cites, else
/// the path derived from the row's sha and start under
/// `<gestion>/.sesiones/gate-logs/` (the one shared join,
/// [`relay_gate::delivery::ruta_log`]), else just the row id. Never a
/// command the binary does not have (AVISO-ROJO-COMANDO).
fn sufijo_log(m: &dyn Mundo, p: &Entrada) -> String {
    if let Some(log) = resto(p, "log") {
        return log.to_string();
    }
    let gestion = m.gestion(p);
    let libro = relay_log::gate::rows_for(&gestion);
    if let Some(log) = relay_gate::cola_linea::fila_resultado(&libro, p)
        .and_then(|f| f.get("log"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        return log.to_string();
    }
    let sha = p
        .sha
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| p.head.as_deref().filter(|s| !s.is_empty()));
    if let (Some(sha), Some(inicio)) = (sha, resto(p, "inicio")) {
        let nombre = format!("{}.log", relay_gate::delivery::log_stem(sha, inicio));
        return relay_gate::delivery::ruta_log(&gestion, &nombre)
            .display()
            .to_string();
    }
    p.id.clone()
}

/// Short precheck-refusal notice naming the rejecting rule verbatim: one
/// line within 160 chars pointing at the gate row. `reserva` budgets the
/// authorization hint appended later to the technical copy.
fn base_rechazo(pr_txt: &str, sufijo: &str, detalle: &str, reserva: usize) -> String {
    const MAX: usize = 160;
    let mut motivo = llano(&relay_core::texto::primera_linea(
        detalle,
        "rechazado sin detalle",
    ));
    let prefijo = format!("[bloqueo] #{pr_txt} merge rechazado · ");
    let sufijo = format!(" · {sufijo}");
    let cupo = MAX.saturating_sub(prefijo.len() + sufijo.len() + reserva);
    while motivo.len() > cupo {
        motivo.pop();
    }
    format!("{prefijo}{motivo}{sufijo}")
}

fn mid_sin_leer(root: &Path, buzon: &str, mid: &str) -> bool {
    Mailbox::new(root, buzon)
        .and_then(|b| b.messages())
        .map(|ms| ms.iter().any(|m| m.id == mid && m.unread()))
        .unwrap_or(false)
}

/// `pr:<repo>#<N>@<head>` for the notice; the repo is the last one recorded
/// for the PR (no new forge queries). Without a PR number or a usable head
/// there is no object and no obligation.
fn objeto_pr(root: &Path, pr: Option<u64>, head: &str) -> Option<String> {
    let n = pr.filter(|n| *n > 0)?;
    if head.is_empty() || head.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    match repo_de_pr(root, n) {
        Some(r) => Some(format!("pr:{r}#{n}@{head}")),
        None => Some(format!("pr:{n}@{head}")),
    }
}

/// Latest `pr_repo` recorded for `pr`, from the typed object feed (the
/// receipt rows `registrar_recibo` wrote; the dead `recibo.escrito` is
/// never read). `None` when no pedido names the PR with a repo.
pub fn repo_de_pr(root: &Path, pr: u64) -> Option<String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).ok()?;
    relay_log::objeto::repo_pr(&base, &pr.to_string()).ok()?
}

/// Ensure the PR commitment the notice owes its PM (PR-AVISO-OBLIGACION,
/// COMPROMISO C4): through the single ensure point, with the alarm text
/// as its fact — `siguiente` returns it verbatim on every later push.
/// The ack never closes it; only a new registered head, the merge or the
/// close of the PR does, via the object.
fn asegurar_obligacion(
    root: &Path,
    para: &str,
    id: &str,
    cuando: &str,
    objeto: &str,
    alarm: &str,
) -> Result<(), String> {
    let base = relay_log::conectar(&relay_log::ruta_db(root)).map_err(|e| e.to_string())?;
    let facts = relay_avisos::siguiente::Hechos {
        alarm: Some(alarm.to_string()),
        ..Default::default()
    };
    relay_avisos::compromiso::asegurar_compromiso(
        &base,
        &relay_avisos::compromiso::EnsureRequest {
            holder: para,
            message_id: id,
            sender: "mergear",
            when: cuando,
            object: objeto,
            origin: "alarma",
            facts: &facts,
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// One notice per mailbox, keyed `(objeto, head)` under the red fact (the
/// caller replaces the previous rows of other classes itself). Emitters of
/// one fact share the row: the authorization copy and the technical copy of
/// one rejection never open two messages in the same mailbox. Returns
/// `(buzon, mid)` of every row written or reused.
#[allow(clippy::too_many_arguments)]
fn enviar_uno(
    root: &Path,
    e: &dyn Entorno,
    clase: &str,
    texto: &str,
    ticket: Option<&str>,
    pr: Option<u64>,
    pm: Option<&str>,
    (objeto, head): (&str, &str),
) -> Result<Vec<(String, String)>, String> {
    let mut destinos: Vec<String> = match pm {
        Some(p) => vec![p.to_string()],
        None => e.destinos(clase, ticket, pr),
    };
    let mut vistos = std::collections::BTreeSet::new();
    destinos.retain(|b| vistos.insert(b.clone()));
    let una = |pm: Option<&str>| -> Result<String, String> {
        envio::enviar(
            root,
            &Envio {
                clase,
                remitente: "mergear",
                texto,
                ticket,
                pr,
                pm,
                objeto: Some(objeto),
                head: Some(head),
                hecho: Some(HECHO_ROJO),
            },
            e,
        )?
        .ok_or_else(|| "aviso sin buzon ni constancia".to_string())
    };
    if destinos.is_empty() {
        // Same fallback as `enviar`: the owner's assistant, with its label.
        return Ok(vec![(e.asistente(), una(None)?)]);
    }
    let mut hechas = Vec::new();
    for buzon in destinos {
        let mid = una(Some(&buzon))?;
        hechas.push((buzon, mid));
    }
    Ok(hechas)
}

/// No JUnit (infrastructure): one notice to the PO, no signature, no return.
pub fn alarma_infra_interrumpida(
    root: &Path,
    p: &Entrada,
    causa: &str,
    e: &dyn Entorno,
) -> Result<Option<String>, String> {
    let cabeza = head_de(p);
    let objeto =
        p.pr.map_or_else(|| "PR None".to_string(), |n| format!("PR {n}"));
    let k = (
        "merge".to_string(),
        objeto,
        format!("{cabeza} · interrumpido"),
    );
    if envio::hecho_enviado(root, &k.0, &k.1, &k.2) {
        return Ok(None);
    }
    let texto = format!(
        "[aviso] interrumpido por infraestructura, reintentado: {}; sin firma ni devolución al PM",
        relay_core::texto::primera_linea(causa, "sin causa")
    );
    envio::enviar(
        root,
        &Envio {
            clase: "bloqueo",
            remitente: "gate-cola",
            texto: &texto,
            ticket: Some(&p.id),
            pr: p.pr,
            hecho: Some(&k.0),
            objeto: Some(&k.1),
            head: Some(&k.2),
            ..Envio::default()
        },
        e,
    )?;
    Ok(Some(texto))
}

/// A red merge notices once per PR: one short line pointing at the gate
/// row, never the detail. A precheck refusal instead names the rejecting
/// rule verbatim (it runs no tests, so there is no count to show). A newer
/// notice replaces the unread previous one
/// (any mailbox); a red main already has waits (same main) or goes back to
/// the queue (main moved) without asking anyone. A red foreign to the PR
/// asks the PM to requeue the same head instead of launching a dev. The
/// authorization class comes from the gate's rejection reason (before
/// `tests fallidos:`), never from test names.
///
/// MERGE-REENCOLAR-MISMO-HEAD: un rojo ajeno a la PR (solo falla fuera de
/// la selección de entrega, con entrega verde) no relanza dev: el aviso
/// pide reencolar el mismo head.
fn rojo_ajeno(m: &dyn Mundo, p: &Entrada, detalle: &str) -> bool {
    let head = head_de(p);
    let libro = relay_log::gate::rows_for(&m.gestion(p));
    let Some(seleccion) = relay_gate::reencolable::seleccion_entrega_verde(&libro, &head) else {
        return false;
    };
    let fallos = atribucion::tests_del_detalle(detalle);
    relay_gate::reencolable::solo_ajenos(&seleccion, true, &fallos)
}
pub fn alarma_merge_rojo(
    root: &Path,
    p: &Entrada,
    estado: &str,
    detalle: &str,
    m: &dyn Mundo,
) -> Result<Option<String>, String> {
    // A PR merged or closed outside the queue (`reemplazado`) owes no gate
    // and blocks nobody: a notice would open an obligation that no event
    // ever closes, and it escalates to the owner.
    if estado == "reemplazado" {
        return Ok(None);
    }
    let e = m.entorno();
    let head = head_de(p);
    let pr_txt = p.pr.map_or_else(|| "None".to_string(), |n| n.to_string());
    let (objeto, hclave) = clave(p.pr, &head);
    let ticket = Some(p.id.as_str());
    let cuando = e.cuando();
    let sufijo = sufijo_log(m, p);
    if estado == "rojo" {
        let tests = atribucion::tests_del_detalle(detalle);
        let (veredicto, _, main) = if cola_reintento::proyecto(p).is_empty() {
            (
                atribucion::NO_CONCLUYENTE.to_string(),
                "sin proyecto para atribuir".to_string(),
                String::new(),
            )
        } else {
            m.atribuir(p, &tests)
        };
        if veredicto == atribucion::MAIN_ROJO {
            let gest = m.gestion(p);
            let actual = m.main_actual(p).unwrap_or_else(|| main.clone());
            let avanzado = actual != main;
            // A head red by tests never goes back on a main move: its code
            // did not change, so the same tests would fail again. Only an
            // infrastructure red with no JUnit may have healed with main.
            let reencola = avanzado && cola_reintento::sin_resultados(Some(p), detalle);
            let (ts, iso) = m.epoch_and_stamp();
            if reencola {
                cola_reintento::reencolar_rojo_de_base(&gest, &p.id, &actual, ts, &iso)
                    .map_err(|x| x.to_string())?;
            } else if !avanzado
                && cola_io::wait(&gest, &p.id, &main, tests.clone(), &iso)
                    .map_err(|x| x.to_string())?
            {
                m.despertar_cola(&gest);
            }
            let fase = if reencola {
                "reencolado"
            } else if avanzado {
                "sin reencola"
            } else {
                "en espera"
            };
            let texto = format!("[bloqueo] #{pr_txt} main rojo, {fase} · {sufijo}");
            let plano = llano(&texto);
            // The consultable row is the record of this text: keyed by the
            // PR, its head and the text, a repeat is a no-op.
            let main_rojo = format!("main-rojo:{main}");
            let constancia = format!("{objeto} {}", head_dicho(&hclave, &plano));
            if relay_log::notice::state_notice_sent(root, "estado", &main_rojo, &constancia) {
                return Ok(None);
            }
            envio::enviar(
                root,
                &Envio {
                    clase: "estado",
                    remitente: "mergear",
                    texto: &texto,
                    ticket,
                    pr: p.pr,
                    objeto: Some(&main_rojo),
                    head: Some(&constancia),
                    ..Envio::default()
                },
                e,
            )?;
            // A main red the queue will not retry leaves the PR with its
            // owner: the PM gets a technical notice that opens an
            // obligation on the PR (PR-AVISO-OBLIGACION). The `estado`
            // notice above stays as-is (consultable, no mailbox).
            let mut propias: Vec<String> = Vec::new();
            if fase == "sin reencola" {
                let pm = p
                    .quien
                    .as_deref()
                    .filter(|q| !q.is_empty())
                    .or_else(|| resto(p, "pm"));
                let texto_pm =
                    format!("[bloqueo] #{pr_txt} main rojo sin reencola, actúa: {sufijo}");
                let objeto_abierto = objeto_pr(root, p.pr, &head);
                let clave_pm = head_dicho(&hclave, &llano(&texto_pm));
                for (buzon, mid) in enviar_uno(
                    root,
                    e,
                    // The `[bloqueo]` text is an escalation: the class
                    // the PO mailbox admits.
                    "bloqueo",
                    &texto_pm,
                    ticket,
                    p.pr,
                    pm,
                    (&objeto, &clave_pm),
                )? {
                    if let Some(objeto) = objeto_abierto.as_deref() {
                        asegurar_obligacion(root, &buzon, &mid, &cuando, objeto, &texto_pm)?;
                    }
                    propias.push(mid);
                }
            }
            // The main red supersedes earlier reds of this PR.
            for f in previas(root, &objeto) {
                if !propias.contains(&f.mid) && mid_sin_leer(root, &f.buzon, &f.mid) {
                    envio::reemplazar(root, &f.buzon, &f.mid, &p.id, &cuando);
                }
            }
            return Ok(Some(texto));
        }
    }
    // A precheck refusal runs no tests: the notice names the rejecting
    // rule verbatim (formulated once by the precheck, propagated here),
    // never a `0 tests` count.
    let base = if estado == "rojo" {
        let n_tests = atribucion::tests_del_detalle(detalle).len();
        if rojo_ajeno(m, p, detalle) {
            format!(
                "[bloqueo] #{pr_txt} merge rojo · {n_tests} tests ajenos a la PR (verdes en entrega) · reencola con `mergear --pr {pr_txt}`, sin lanzar dev · {sufijo}"
            )
        } else {
            format!("[bloqueo] #{pr_txt} merge rojo · {n_tests} tests · {sufijo}")
        }
    } else {
        base_rechazo(&pr_txt, &sufijo, detalle, 0)
    };
    let plano_base = llano(&base);
    if dicho(root, &objeto, &hclave, &plano_base) {
        return Ok(None);
    }
    let clave_base = head_dicho(&hclave, &plano_base);
    // The rejection reason is the part before the test list; test names
    // (like `test_frontera_…`) never decide the class.
    let motivo = detalle
        .split_once("tests fallidos:")
        .map_or(detalle, |(m, _)| m)
        .to_lowercase();
    let con_autorizacion = motivo.contains("candado") || motivo.contains("frontera");
    let pm = p
        .quien
        .as_deref()
        .filter(|q| !q.is_empty())
        .or_else(|| resto(p, "pm"));
    // (buzon, mid) of every row written.
    let mut hechas: Vec<(String, String)> = Vec::new();
    let mut mid_autorizacion: Option<String> = None;
    if con_autorizacion {
        let enviadas = enviar_uno(
            root,
            e,
            // Asking the signer to authorize is a decision for the
            // mailbox that signs/merges (PO-only-action class).
            "decision",
            &base,
            ticket,
            p.pr,
            None,
            (&objeto, &clave_base),
        )?;
        mid_autorizacion = enviadas.first().map(|(_, m)| m.clone());
        hechas.extend(enviadas);
    }
    let texto_tec = match mid_autorizacion.as_deref() {
        Some(a) => {
            let resto = format!(
                " Pide autorización con `mergear --pr {pr_txt} --candados-ok \"<motivo>\"` ({a})."
            );
            // The refusal copy already budgets the hint so the line stays
            // within 160 chars; a red keeps its short text as is.
            let base_corta = if estado == "rojo" {
                base.clone()
            } else {
                base_rechazo(&pr_txt, &sufijo, detalle, resto.len())
            };
            format!("{base_corta}{resto}")
        }
        None => base.clone(),
    };
    let objeto_abierto = objeto_pr(root, p.pr, &head);
    for (buzon, mid) in enviar_uno(
        root,
        e,
        // The `[bloqueo]` text is an escalation: the class the PO
        // mailbox admits.
        "bloqueo",
        &texto_tec,
        ticket,
        p.pr,
        pm,
        (&objeto, &clave_base),
    )? {
        hechas.push((buzon.clone(), mid.clone()));
        // The technical notice asks the PM to act on the PR: it opens an
        // obligation on the PR object (PR-AVISO-OBLIGACION). The ack never
        // closes it; a new registered head, the merge or the close does.
        if let Some(objeto) = objeto_abierto.as_deref() {
            asegurar_obligacion(root, &buzon, &mid, &cuando, objeto, &texto_tec)?;
        }
    }
    // The newer red replaces the unread previous ones (any mailbox).
    for f in previas(root, &objeto) {
        if hechas.iter().any(|(_, m)| *m == f.mid) || !mid_sin_leer(root, &f.buzon, &f.mid) {
            continue;
        }
        let por = hechas
            .iter()
            .find(|(b, _)| *b == f.buzon)
            .or_else(|| hechas.first())
            .map(|(_, m)| m.as_str());
        if let Some(nuevo) = por {
            envio::reemplazar(root, &f.buzon, &f.mid, nuevo, &cuando);
        }
    }
    Ok(Some(texto_tec))
}

/// The PR merged: retire its unread red notices, pointing at the merge
/// notice. The merge notice itself (`aviso`) stays unread.
pub fn retirar_rojos_mergeados(root: &Path, pr: u64, aviso: &str, cuando: &str) -> usize {
    let objeto = format!("PR {pr}");
    let mut n = 0;
    for f in previas(root, &objeto) {
        if f.mid != aviso && mid_sin_leer(root, &f.buzon, &f.mid) {
            envio::reemplazar(root, &f.buzon, &f.mid, aviso, cuando);
            n += 1;
        }
    }
    n
}
