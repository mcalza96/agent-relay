//! The engine's side of the outbox effects a mailbox cannot run (MD-7):
//! role mailboxes come from the project registry, never a fixed `PO`, and
//! the gate verdict becomes the `agent-relay/gate` commit status.

use std::path::Path;

use relay_avisos::compromiso::{Compromiso, Situacion, Supervisor, Titular};
use relay_avisos::drenar::Ejecutor;
use serde_json::Value;

/// Effects runner over the inbox root `raiz`.
///
/// One runner serves one drain pass, and the pass asks it about every open
/// commitment: the board, the receipts, the git memo, the launch records
/// and the board rows are read once per pass and shared by every question
/// (DRENAR-MEMO-PASADA). The drain only writes commitments and mailboxes,
/// never these sources.
pub struct EfectosMotor<'a> {
    /// Inbox root: receipts, registry lookup and the status ledger.
    pub raiz: &'a Path,
    memo: Memo,
}

/// Per-pass reads of [`EfectosMotor`].
#[derive(Default)]
struct Memo {
    filas: std::cell::OnceCell<Vec<(String, String, Vec<String>)>>,
    recibos: std::cell::OnceCell<std::collections::BTreeMap<String, Value>>,
    diffs: std::cell::OnceCell<crate::proyeccion::CacheDiffs>,
    lanzamientos: std::cell::OnceCell<Vec<crate::destinatario::Lanzamiento>>,
    procesados: std::cell::OnceCell<std::collections::HashSet<String>>,
    tablero: std::cell::OnceCell<Vec<relay_avisos::drenar::BoardRow>>,
    supervisor: std::cell::OnceCell<Supervisor>,
}

impl<'a> EfectosMotor<'a> {
    /// A runner for one pass over `raiz`, with an empty memo.
    #[must_use]
    pub fn new(raiz: &'a Path) -> Self {
        Self {
            raiz,
            memo: Memo::default(),
        }
    }

    fn gestion(&self) -> &Path {
        self.raiz.parent().unwrap_or(self.raiz)
    }

    fn lecturas(&self) -> Lecturas<'_> {
        Lecturas {
            filas: self
                .memo
                .filas
                .get_or_init(|| relay_core::status_table::board_rows(self.gestion())),
            recibos: self
                .memo
                .recibos
                .get_or_init(|| relay_log::receipts_at(self.raiz)),
            diffs: self
                .memo
                .diffs
                .get_or_init(|| crate::proyeccion::CacheDiffs::persistente(self.gestion())),
            lanzamientos: self
                .memo
                .lanzamientos
                .get_or_init(|| crate::destinatario_envio::lanzamientos_de(self.raiz)),
            procesados: self
                .memo
                .procesados
                .get_or_init(|| crate::destinatario_envio::procesados_de(self.raiz)),
        }
    }
}

/// The shared reads one question needs.
struct Lecturas<'m> {
    filas: &'m [(String, String, Vec<String>)],
    recibos: &'m std::collections::BTreeMap<String, Value>,
    diffs: &'m crate::proyeccion::CacheDiffs,
    lanzamientos: &'m [crate::destinatario::Lanzamiento],
    procesados: &'m std::collections::HashSet<String>,
}

/// Whether another live delivered receipt owns PR `pr` of `proyecto`:
/// the delivered receipts of the PR come from the one reader
/// ([`relay_request::recibos::pedidos_de_pr`]), filtered by project
/// because PR numbers are per repo (CAUSAS-Y-DESCARTE).
fn otra_viva_de_la_pr(raiz: &Path, pedido: &str, pr: u64, proyecto: &str) -> bool {
    relay_request::recibos::pedidos_de_pr(raiz, pr)
        .into_iter()
        .filter(|id| id != pedido)
        .any(|id| {
            relay_engine_base::receipt_base::show(raiz, &id)
                .and_then(|d| d.get("project").and_then(Value::as_str).map(str::to_string))
                .as_deref()
                == Some(proyecto)
        })
}

impl Ejecutor for EfectosMotor<'_> {
    /// The one liveness owner (VIVEZA-RESTO): see [`sesion_viva`].
    fn dev_vivo(&self, registro: &Value) -> bool {
        sesion_viva(self.raiz, registro)
    }
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        relay_config::buzon_de_rol_en(self.raiz, rol)
    }

    fn es_buzon_de_rol(&self, buzon: &str) -> bool {
        let cfg = crate::avisos_real::config_de(self.raiz);
        relay_config::roles::es_pm(buzon, &cfg)
    }

    fn publicar_estado(&self, pedido: &str, head: &str, verde: bool) -> Result<(), String> {
        let proyecto = relay_engine_base::receipt_base::show(self.raiz, pedido)
            .and_then(|d| d.get("project").cloned())
            .and_then(|v| v.as_str().map(str::to_string))
            .ok_or_else(|| format!("{pedido}: el recibo no nombra su proyecto"))?;
        relay_git::github::estado::publicar(Path::new(&proyecto), head, verde)
    }

    fn detener_sesion(&self, pedido: &str, sesion: &str) -> Result<(), String> {
        // The harness is the receipt's own; the factory resolves it by name.
        let datos = relay_engine_base::receipt_base::show(self.raiz, pedido).unwrap_or(Value::Null);
        let harness = datos
            .get("harness")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        // The one stop door, shared with the CLI and the delivered-dev
        // closure (DETENER-CON-PRUEBA): the outbox keeps the row on
        // `SinPrueba`.
        match crate::detencion::detener(self.raiz, pedido, &harness, sesion, &datos) {
            relay_core::proceso::Detencion::Probada(_) => Ok(()),
            relay_core::proceso::Detencion::SinPrueba(razon) => Err(razon),
        }
    }

    fn retirar_worktree(&self, pedido: &str) -> Result<Option<String>, String> {
        let puerto = crate::recursos::puerto_real(self.raiz);
        let retiro = crate::recursos::retirar_de_transicion(
            self.raiz,
            pedido,
            &relay_git::arbol::GitCli,
            Some(&puerto),
        );
        Ok(retiro.aviso)
    }

    fn lanzar_revisores(&self, pedido: &str, head: &str) -> Result<(), String> {
        crate::revisores::lanzar_ronda(self.raiz, pedido, head, &relay_git::arbol::GitCli)
            .map(|_| ())
    }

    fn detener_revisores(&self, pedido: &str) -> Result<(), String> {
        crate::revisores::detener_ronda(self.raiz, pedido, &crate::revisores::detener_sesion)
    }

    fn cerrar_pr(&self, pedido: &str) -> Result<(), String> {
        let datos = relay_engine_base::receipt_base::show(self.raiz, pedido).unwrap_or(Value::Null);
        let Some(pr) = datos.get("pr").and_then(Value::as_u64).filter(|n| *n > 0) else {
            return Ok(());
        };
        let proyecto = datos.get("project").and_then(Value::as_str).unwrap_or("");
        if proyecto.is_empty() {
            return Ok(());
        }
        // A newer live receipt of the same PR owns it: closing would kill the
        // rework that replaced this request.
        if otra_viva_de_la_pr(self.raiz, pedido, pr, proyecto) {
            return Ok(());
        }
        let mut gh = relay_git::GhCli;
        relay_git::retirar_pr(
            &mut gh,
            proyecto,
            pr,
            &format!("Pedido {pedido} descartado: se cierra su PR."),
        )
        .map(|_| ())
    }

    fn situacion_ticket(&self, ticket: &str) -> Situacion {
        situacion_con(self.raiz, ticket, &self.lecturas())
    }

    fn compromiso(&self) -> Compromiso {
        let cfg = crate::avisos_real::config_de(self.raiz);
        match cfg.compromiso {
            Some(c) => {
                let (plazo_secs, n_dev, n_arriba) = c.valores();
                Compromiso {
                    plazo_secs,
                    n_dev,
                    n_arriba,
                }
            }
            None => Compromiso::default(),
        }
    }

    fn titular(&self, buzon: &str) -> Titular {
        titular_con(self.raiz, buzon, &self.lecturas())
    }

    fn pm_del_ticket(&self, ticket: &str) -> Option<String> {
        let cfg = crate::avisos_real::config_de(self.raiz);
        pm_de_filas(self.lecturas().filas, ticket, &cfg)
    }

    fn dueno(&self) -> Option<String> {
        let dueno = crate::avisos_real::asistente(self.raiz);
        (!dueno.is_empty()).then_some(dueno)
    }

    fn supervisor(&self) -> Supervisor {
        *self.memo.supervisor.get_or_init(|| {
            let cfg = crate::avisos_real::config_de(self.raiz);
            let dueno_secs = cfg.supervisor.unwrap_or_default().dueno_secs();
            Supervisor {
                dueno_secs,
                vida: crate::avisos_real::vida_supervisor(self.raiz),
            }
        })
    }

    fn board_rows(&self) -> Vec<relay_avisos::drenar::BoardRow> {
        self.memo
            .tablero
            .get_or_init(|| board_rows(self.raiz))
            .clone()
    }

    fn libre_gb(&self, raiz: &std::path::Path) -> f64 {
        relay_avisos::disco::libre_gb(raiz)
    }
    /// Build-cache dirs of every registered project: the low-disk notice
    /// sizes them next to the home, the worktree roots and the temp roots
    /// (TMP-HUERFANOS). Measured only when the notice fires (low disk),
    /// so the registry walk never costs a healthy tick.
    fn top_extras(&self) -> Vec<std::path::PathBuf> {
        let casa = relay_core::entorno::agent_relay_dir();
        let proyectos: Vec<(std::path::PathBuf, std::path::PathBuf)> =
            relay_engine_base::contexto::proyectos_registrados(casa.as_deref())
                .into_iter()
                .filter(|(_, g)| std::path::Path::new(g).is_dir())
                .map(|(repo, gestion)| {
                    (
                        std::path::PathBuf::from(repo),
                        std::path::PathBuf::from(gestion),
                    )
                })
                .collect();
        crate::lanzador::cupo_maquina::cache_candidates(&proyectos)
            .into_iter()
            .map(|c| c.dir)
            .collect()
    }
    fn despertar(&self, buzon: &str) {
        if let Some(exe) = relay_core::entorno::exe_actual() {
            crate::avisos_real::despertar_buzon(&exe, self.raiz, buzon);
        }
    }
}

/// Receipt states where a running attempt holds the ticket (launching,
/// launched, in gate), in either spelling. Queue states (`queued`,
/// `encolado`) are not read here: a launcher queue file holds the ticket
/// (see [`cola_con_espera_normal`]), so a stale receipt alone never counts.
const EN_CURSO: [&str; 5] = ["launching", "launched", "lanzado", "in_gate", "en_gate"];

/// Receipt states of a launched attempt whose session must still run to
/// hold the ticket. A dead session stops holding: the commitment shows
/// again instead of waiting on nobody.
const CON_SESION: [&str; 3] = ["launching", "launched", "lanzado"];

/// The one liveness question the launcher and the motor already use for
/// `sin-dev-vivo` (see `motor_real::sesion_viva`), answered by
/// [`crate::reacciones::viveza_de`]: a running turn lives, and so does an
/// idle session whose recorded dev process still runs
/// (VIVEZA-INACTIVA-NO-ES-MUERTA). An unanswerable harness stays alive
/// (fail closed: a working dev is never declared stopped).
#[must_use]
pub fn sesion_viva(raiz: &Path, datos: &Value) -> bool {
    sesion_viva_con(&crate::recursos::puerto_real(raiz), datos)
}

/// [`sesion_viva`] over a port the caller already holds: one store snapshot
/// answers both the caller's own reads and the liveness question.
#[must_use]
pub fn sesion_viva_con(puerto: &dyn crate::lanzador::encolar::Puerto, datos: &Value) -> bool {
    !matches!(
        crate::reacciones::viveza_de(
            datos,
            Some(puerto),
            relay_core::proceso::viva,
            relay_core::proceso::sigue
        ),
        crate::reacciones::Viveza::Muerta
    )
}

/// Whether a launcher queue file still holds `ticket` inside its normal
/// wait (COMPROMISO-DEV-VIVO): the PM's launch is done, so the commitment
/// does not push while the order waits for a slot. Past the owner's
/// normal queue wait ([`crate::stuck::STUCK_TIMEOUT_S`], the same deadline
/// the stuck sweep uses for `encolado`) the wait is no longer normal and
/// the commitment shows again. Fail-closed: an unreadable stamp keeps the
/// hold instead of inventing a wait away.
#[must_use]
pub fn cola_con_espera_normal(raiz: &Path, ticket: &str) -> bool {
    let ahora = relay_core::entorno::epoch_now();
    cola_del_ticket(raiz, ticket).is_ok_and(|cola| {
        cola.iter().any(|e| {
            let inicio = relay_core::reloj::epoch_of(&e.ts)
                .map(|s| s as f64)
                .or_else(|| relay_core::tiempo::parsear_iso(&e.ts));
            match inicio {
                Some(i) => ahora - i <= crate::stuck::STUCK_TIMEOUT_S,
                None => true,
            }
        })
    })
}

/// The open launch-queue entries of `ticket`: waiting, claimed or blocked.
/// A request whose receipt already ended is not open, whatever queue file
/// it left behind (an old `.json.claim` outlives its request). An
/// unreadable queue is an error, never an empty one.
fn cola_del_ticket(raiz: &Path, ticket: &str) -> Result<Vec<relay_log::QueueEntry>, String> {
    let mut cola = relay_log::queue_at_strict(raiz)?;
    cola.retain(|e| {
        [".json", ".json.claim", ".json.blocked"].contains(&e.suffix.as_str())
            && e.data.get("ticket").and_then(Value::as_str) == Some(ticket)
            && !crate::destinatario_envio::recibo_terminal(
                raiz,
                e.name.strip_suffix(&e.suffix).unwrap_or(&e.name),
            )
    });
    Ok(cola)
}

/// COMPROMISO C1: where `ticket` stands, from the board, its receipts and
/// main. Done means integrated (the derivation the launch check uses) or
/// every board row `dropped`; out of the holder's hands means a live attempt,
/// a delivered PR in review, or a `deferred` row.
#[must_use]
pub fn situacion_ticket(raiz: &Path, ticket: &str) -> Situacion {
    EfectosMotor::new(raiz).situacion_ticket(ticket)
}

fn situacion_con(raiz: &Path, ticket: &str, l: &Lecturas<'_>) -> Situacion {
    let gestion = raiz.parent().unwrap_or(raiz);
    let estados: Vec<Option<String>> = l
        .filas
        .iter()
        .filter(|(_, id, _)| id == ticket)
        .map(|(_, _, c)| {
            relay_engine_base::proyeccion::status::estado_escrito(
                c.get(3).map_or("", String::as_str),
            )
        })
        .collect();
    if !estados.is_empty() && estados.iter().all(|e| e.as_deref() == Some("dropped")) {
        return Situacion::Hecho("dropped".to_string());
    }
    let recibos = l.recibos;
    let derivada = crate::proyeccion::tickets::derivacion(
        ticket,
        recibos,
        l.diffs,
        gestion,
        &std::collections::BTreeSet::new(),
    );
    if derivada == crate::proyeccion::tickets::Derivacion::Cerrada {
        return Situacion::Hecho("integrado".to_string());
    }
    if estados.iter().any(|e| e.as_deref() == Some("deferred")) {
        return Situacion::Fuera;
    }
    // COMPROMISO-DEV-VIVO: a queued launcher order holds the ticket while it
    // waits for a slot inside the normal wait; the PM's launch is done.
    if cola_con_espera_normal(raiz, ticket) {
        return Situacion::Fuera;
    }
    let vivo = recibos
        .iter()
        // A review round's receipt is never the dev's life (DEV-VIDA-INTENTO,
        // caso medido): its session says nothing about the dev of the pedido.
        .filter(|(id, d)| {
            !id.starts_with(crate::revisores::PREFIJO) && !crate::revisores::es_revision(d)
        })
        .map(|(_, d)| d)
        .filter(|d| d.get("ticket").and_then(|v| v.as_str()) == Some(ticket))
        .any(|d| {
            let estado = d.get("status").and_then(|v| v.as_str()).unwrap_or("");
            // A launched attempt only holds while its session still runs;
            // a dead session without delivery shows again.
            if CON_SESION.contains(&estado) {
                return sesion_viva(raiz, d);
            }
            EN_CURSO.contains(&estado)
                || (estado == "delivered" && d.get("pr").is_some_and(|p| !p.is_null()))
        });
    if vivo {
        Situacion::Fuera
    } else {
        Situacion::Espera
    }
}

/// Every STATUS board row (COMPROMISO-C2): ticket, lane holder if the cell
/// names a managed role mailbox (same rule as [`pm_del_ticket`]), and the
/// written state normalized through `estado_escrito`. Duplicate rows for one
/// ticket collapse to the first, like every other board reader here.
#[must_use]
pub fn board_rows(raiz: &Path) -> Vec<relay_avisos::drenar::BoardRow> {
    let gestion = raiz.parent().unwrap_or(raiz);
    let cfg = crate::avisos_real::config_de(raiz);
    let filas = crate::proyeccion::lanzables(&crate::proyeccion::Entrada {
        gestion,
        casa: None,
        ahora_min: None,
        estados: None,
    });
    let en_espera: std::collections::BTreeSet<&str> = filas
        .iter()
        .filter(|f| f.espera_ajena)
        .map(|f| f.ticket.as_str())
        .collect();
    let motivos: std::collections::BTreeMap<&str, &str> = filas
        .iter()
        .filter_map(|f| Some((f.ticket.as_str(), f.motivo.as_deref()?)))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut rows = Vec::new();
    for (_, ticket, celdas) in relay_core::status_table::board_rows(gestion) {
        if !seen.insert(ticket.clone()) {
            continue;
        }
        let holder = celdas
            .get(1)
            .map(|c| {
                c.trim()
                    .trim_matches(|ch| ch == '*' || ch == ' ')
                    .to_string()
            })
            .filter(|c| relay_config::roles::es_pm(c, &cfg));
        let state = celdas
            .get(3)
            .and_then(|c| relay_engine_base::proyeccion::status::estado_escrito(c))
            .unwrap_or_default();
        rows.push(relay_avisos::drenar::BoardRow {
            waiting: en_espera.contains(ticket.as_str()),
            motivo: motivos.get(ticket.as_str()).map(|m| (*m).to_string()),
            ticket,
            holder,
            state,
        });
    }
    rows
}

/// Holder that owns the board row of `ticket` (its `Lane` cell), if any.
#[must_use]
pub fn pm_del_ticket(raiz: &Path, ticket: &str) -> Option<String> {
    let gestion = raiz.parent().unwrap_or(raiz);
    let cfg = crate::avisos_real::config_de(raiz);
    pm_de_filas(&relay_core::status_table::board_rows(gestion), ticket, &cfg)
}

fn pm_de_filas(
    filas: &[(String, String, Vec<String>)],
    ticket: &str,
    cfg: &relay_config::ProyectoConfig,
) -> Option<String> {
    filas
        .iter()
        .find(|(_, id, _)| id == ticket)
        .and_then(|(_, _, celdas)| celdas.get(1).cloned())
        .map(|c| {
            c.trim()
                .trim_matches(|ch| ch == '*' || ch == ' ')
                .to_string()
        })
        .filter(|c| relay_config::roles::es_pm(c, cfg))
}

/// COMPROMISO C3: whether the holder `buzon` is gone. A `dev-` holder is
/// gone when no live launch record stands behind it and no queued request
/// waits for its ticket; a dev whose session sits idle on a launched,
/// undelivered request is the dev rung's push, not a disappearance. Any
/// other mailbox exists only as a role mailbox (from the project
/// registry) or a registered PM session; without a PM registry no PM
/// mailbox can be told from a ghost, so PM mailboxes pass (the same
/// fail-open as the send validation).
#[must_use]
pub fn titular(raiz: &Path, buzon: &str) -> Titular {
    EfectosMotor::new(raiz).titular(buzon)
}

fn titular_con(raiz: &Path, buzon: &str, l: &Lecturas<'_>) -> Titular {
    if let Some(ticket) = buzon.strip_prefix("dev-") {
        if dev_idle_sin_entrega(raiz, ticket, l) {
            return Titular::IdleSinEntrega;
        }
        return if dev_titular_terminado(raiz, ticket, l) {
            Titular::Terminado
        } else {
            Titular::Existe
        };
    }
    if buzon_existe(raiz, buzon) {
        Titular::Existe
    } else {
        Titular::Terminado
    }
}

/// A live (not processed, not terminal) launch record of `ticket` whose
/// receipt still says launched, whose session the harness sees idle and
/// whose dev no longer lives ([`sesion_viva`]): an idle session with its
/// recorded process still running is working (a background command), not
/// waiting for the dev rung's push (VIVEZA-INACTIVA-NO-ES-MUERTA).
fn dev_idle_sin_entrega(raiz: &Path, ticket: &str, l: &Lecturas<'_>) -> bool {
    use crate::destinatario::es_terminal;
    use crate::destinatario_envio::estado_recibo;
    let procesados = l.procesados;
    let puerto = crate::recursos::puerto_real(raiz);
    l.lanzamientos.iter().any(|p| {
        // A reviewer's record beside the pedido is neither the dev's life nor
        // its death (DEV-VIDA-INTENTO, caso medido).
        !crate::revisores::es_revision(&p.datos)
            && !p.id.starts_with(crate::revisores::PREFIJO)
            && p.ticket == ticket
            && !p.sesion.is_empty()
            && !procesados.contains(&p.sesion)
            && !es_terminal(&p.estado)
            && !p.id.is_empty()
            && !crate::destinatario_envio::recibo_terminal(raiz, &p.id)
            && matches!(
                estado_recibo(raiz, &p.id).as_deref(),
                Some("lanzado" | "launched" | "launching")
            )
            && crate::reacciones::ociosa(&p.datos, Some(&puerto))
            && !sesion_viva(raiz, &p.datos)
    })
}

/// No live launch record and no queued request of `ticket`: the dev
/// holder (`dev-<ticket>`) is gone for good.
fn dev_titular_terminado(raiz: &Path, ticket: &str, l: &Lecturas<'_>) -> bool {
    use crate::destinatario::es_terminal;
    let procesados = l.procesados;
    let vivo = l.lanzamientos.iter().any(|p| {
        !crate::revisores::es_revision(&p.datos)
            && !p.id.starts_with(crate::revisores::PREFIJO)
            && p.ticket == ticket
            && !p.sesion.is_empty()
            && !procesados.contains(&p.sesion)
            && !es_terminal(&p.estado)
            && (p.id.is_empty() || !crate::destinatario_envio::recibo_terminal(raiz, &p.id))
    });
    if vivo {
        return false;
    }
    // A request still in the launch queue has no launch record yet: its
    // dev has not started, it has not finished either. A blocked one waits
    // for a relaunch, not for a dev; a review request is not the dev's; an
    // unreadable queue proves nothing.
    cola_del_ticket(raiz, ticket).is_ok_and(|cola| {
        !cola
            .iter()
            .any(|e| e.suffix != ".json.blocked" && !crate::revisores::es_revision(&e.data))
    })
}

/// Whether `buzon` is a role mailbox of the project or a registered PM.
fn buzon_existe(raiz: &Path, buzon: &str) -> bool {
    let cfg = crate::avisos_real::config_de(raiz);
    let roles = relay_config::roles_efectivos(&cfg);
    let mut nombres: Vec<&str> = roles.keys().map(String::as_str).collect();
    nombres.push("po");
    nombres.push("tecnica");
    if nombres
        .iter()
        .any(|rol| relay_config::roles::buzon_de_rol(&roles, rol) == Some(buzon))
    {
        return true;
    }
    buzon == crate::avisos_real::asistente(raiz)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use serde_json::json;

    /// Declares role mailboxes in the gestion's config.
    fn declara(gestion: &std::path::Path, pares: &[(&str, &str)]) {
        let dir = gestion.join(".agent-relay");
        std::fs::create_dir_all(&dir).unwrap();
        let texto: String = pares
            .iter()
            .map(|(rol, buzon)| format!("[roles.{rol}]\nbuzon = \"{buzon}\"\n"))
            .collect();
        std::fs::write(dir.join("proyecto.toml"), texto).unwrap();
    }

    /// CAUSAS-Y-DESCARTE: PR numbers are per repo, so a delivered receipt
    /// of the same number in another project does not own this PR; only
    /// one in the same project blocks closing it.
    #[test]
    fn otra_viva_de_la_pr_exige_el_mismo_proyecto() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        let escribir = |id: &str, proyecto: &str| {
            let ruta = relay_log::live_receipt_path(&inbox, id);
            std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
            std::fs::write(
                ruta,
                json!({"id": id, "status": "delivered", "pr": 7, "project": proyecto}).to_string(),
            )
            .unwrap();
        };
        escribir("P-viejo", "/repo-a");
        escribir("P-ajeno", "/repo-b");
        assert!(
            !otra_viva_de_la_pr(&inbox, "P-viejo", 7, "/repo-a"),
            "la PR 7 de otro repo no bloquea el cierre"
        );
        escribir("P-nuevo", "/repo-a");
        assert!(
            otra_viva_de_la_pr(&inbox, "P-viejo", 7, "/repo-a"),
            "una entrega viva de la misma PR en el mismo proyecto sí"
        );
        assert!(
            !otra_viva_de_la_pr(&inbox, "P-ajeno", 7, "/repo-b"),
            "el único recibo de repo-b es el propio: no se bloquea a sí mismo"
        );
    }

    #[test]
    fn board_rows_read_ticket_lane_and_written_state() {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path();
        std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
        declara(gestion, &[("pm-x", "PM-x"), ("pm-y", "PM-y")]);
        std::fs::write(
            gestion.join("epic-x").join("STATUS.md"),
            "| Ticket | Lane | Depends on | Estado |\n\
             | T-1 algo | PM-x | x | pending |\n\
             | T-2 otra | PM-y | x | dropped |\n\
             | T-3 libre | solo lectura | x | pending |\n",
        )
        .unwrap();
        let rows = board_rows(&gestion.join("inbox"));
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert_eq!(rows[0].ticket, "T-1");
        assert_eq!(rows[0].holder.as_deref(), Some("PM-x"));
        assert_eq!(rows[0].state, "pending");
        assert!(!rows[0].ended());
        assert_eq!(rows[1].ticket, "T-2");
        assert_eq!(rows[1].state, "dropped");
        assert!(rows[1].ended());
        assert_eq!(rows[2].ticket, "T-3");
        assert_eq!(rows[2].holder, None);
    }

    /// DRENAR-MEMO-PASADA: one runner is one pass; the board is read once
    /// and every later question of the pass answers from that read. A new
    /// runner (the next pass) sees the change.
    #[test]
    fn una_pasada_lee_el_tablero_una_vez() {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path();
        declara(gestion, &[("pm-x", "PM-x"), ("pm-y", "PM-y")]);
        let status = gestion.join("epic-x").join("STATUS.md");
        std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
        std::fs::write(
            &status,
            "| Ticket | Lane | Depends on | Estado |\n\
             | T-1 algo | PM-x | x | pending |\n",
        )
        .unwrap();
        let inbox = gestion.join("inbox");
        let pasada = EfectosMotor::new(&inbox);
        assert_eq!(pasada.pm_del_ticket("T-1").as_deref(), Some("PM-x"));
        std::fs::write(
            &status,
            "| Ticket | Lane | Depends on | Estado |\n\
             | T-1 algo | PM-y | x | pending |\n",
        )
        .unwrap();
        assert_eq!(pasada.pm_del_ticket("T-1").as_deref(), Some("PM-x"));
        assert_eq!(
            EfectosMotor::new(&inbox).pm_del_ticket("T-1").as_deref(),
            Some("PM-y")
        );
    }

    /// SESION-DETENER-AL-CERRAR: the receipt's harness, not a literal in the
    /// engine, picks how the session stops. A claude receipt runs
    /// `claude stop <short id>` (a PATH double records it); a codex receipt
    /// with no recorded pid says the real exit.
    // The double is a `#!/bin/sh` script (WIN-CI-BLOQUEANTE); Windows has no
    // `sh`. The engine's stop path is covered on Windows by relay-core.
    #[cfg(unix)]
    #[test]
    fn the_receipt_harness_picks_how_the_session_stops() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        let lanzar = inbox.join(".lanzar");
        std::fs::create_dir_all(&lanzar).unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = dir.path().join("argv.log");
        let claude = bin.join("claude");
        std::fs::write(
            &claude,
            format!(
                "#!/bin/sh\n\
                 if [ \"$1\" = \"stop\" ]; then echo \"$@\" >> '{}'; fi\n\
                 if [ \"$1\" = \"agents\" ]; then printf '[]'; fi\n",
                log.display()
            ),
        )
        .unwrap();
        relay_core::fs::make_executable(&claude).unwrap();
        let recibo = |id: &str, harness: &str| {
            let ruta = relay_log::live_receipt_path(&inbox, id);
            std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
            std::fs::write(ruta, format!("{{\"harness\":\"{harness}\"}}")).unwrap();
        };
        recibo("P-claude", "claude");
        recibo("P-codex", "codex");
        let path = std::env::var("PATH").unwrap_or_default();
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));
        let motor = EfectosMotor::new(&inbox);
        let claude_res = motor.detener_sesion("P-claude", "c8563b52-cb63-4878");
        let codex_res = motor.detener_sesion("P-codex", "thread-1");
        std::env::set_var("PATH", path);
        assert_eq!(claude_res, Ok(()));
        assert_eq!(
            std::fs::read_to_string(&log).unwrap().trim(),
            "stop c8563b52"
        );
        assert!(codex_res.unwrap_err().contains("a mano"));
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
    }

    /// DEV-VIDA-INTENTO, caso medido (M-19873/M-6973): a reviewer's session
    /// registered beside the pedido is neither the dev's life nor its death.
    /// Before the fix the idle reviewer read as an idle, undelivered dev (a
    /// false `IdleSinEntrega` push) and the busy one kept the ticket alive.
    #[test]
    fn un_revisor_junto_al_pedido_no_cuenta_como_vida_ni_muerte_del_dev() {
        use relay_avisos::compromiso::{Situacion, Titular};

        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        let lanzar = inbox.join(".lanzar");
        std::fs::create_dir_all(&lanzar).unwrap();
        // The harness store: one reviewer session idle, one busy.
        let db = dir.path().join("opencode.db");
        let base = rusqlite::Connection::open(&db).unwrap();
        base.execute_batch(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, time_archived INTEGER, \
             time_busy INTEGER, time_idle INTEGER, title TEXT)",
        )
        .unwrap();
        for (sesion, busy, idle) in [
            ("ses_rev_ociosa_1", 100, 200),
            ("ses_rev_ocupada_2", 200, 100),
            ("ses_dev_viva_3", 200, 100),
        ] {
            base.execute(
                "INSERT INTO session_v2 (id, time_archived, time_busy, time_idle, title) \
                 VALUES (?1, NULL, ?2, ?3, 'revisor-T')",
                rusqlite::params![sesion, busy, idle],
            )
            .unwrap();
        }
        drop(base);
        std::env::set_var("OPENCODE_DB", &db);
        // Two review rounds over the same ticket: one idle, one busy, plus
        // the dev's own live record. The launch record keeps its role and
        // the prefix survives anyway.
        let log = [
            json!({"id": "REV-T--aaaa--inverso", "ticket": "T", "session": "ses_rev_ociosa_1", "status": "lanzado", "rol": "revisor"}),
            json!({"id": "REV-T--aaaa--comportamiento", "ticket": "T", "session": "ses_rev_ocupada_2", "status": "lanzado", "rol": "revisor"}),
            json!({"id": "P-dev-vivo", "ticket": "T", "session": "ses_dev_viva_3", "status": "lanzado"}),
        ];
        std::fs::write(
            lanzar.join("log"),
            log.iter().map(|l| format!("{l}\n")).collect::<String>(),
        )
        .unwrap();
        for (id, sesion) in [
            ("REV-T--aaaa--inverso", "ses_rev_ociosa_1"),
            ("REV-T--aaaa--comportamiento", "ses_rev_ocupada_2"),
        ] {
            std::fs::write(
                lanzar.join(format!("{id}.delivery")),
                json!({"id": id, "ticket": "T", "status": "lanzado", "session": sesion, "harness": "opencode"})
                    .to_string(),
            )
            .unwrap();
        }
        assert_eq!(
            titular(&inbox, "dev-T"),
            Titular::Existe,
            "la sesión ociosa del revisor no es la muerte del dev"
        );
        assert_eq!(
            situacion_ticket(&inbox, "T"),
            Situacion::Espera,
            "la sesión ocupada del revisor no es la vida del dev"
        );
    }

    /// A gestion inbox with a queue row of ticket `T` in the table, no file.
    fn inbox_con_fila(sufijo: &str, datos: &Value) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
        relay_log::conectar(&relay_log::ruta_db(&inbox))
            .unwrap()
            .execute(
                "INSERT INTO recibos(id, datos, huella, sufijo, ts) \
                 VALUES('T--1', ?1, 'h', ?2, '2026-12-22T00:00:00Z')",
                rusqlite::params![datos.to_string(), sufijo],
            )
            .unwrap();
        (dir, inbox)
    }

    /// TITULAR-LEE-LA-COLA: the queue lives in the table; a pending request
    /// without a file is a dev that has not started, and its commitment
    /// survives the pass.
    #[test]
    fn a_request_queued_only_in_the_table_keeps_its_dev_and_commitment() {
        let pedido = json!({"id": "T--1", "ticket": "T", "status": "encolado"});
        let (_dir, inbox) = inbox_con_fila(".json", &pedido);
        assert_eq!(titular(&inbox, "dev-T"), Titular::Existe);
        assert_eq!(titular(&inbox, "dev-OTRO"), Titular::Terminado);

        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let abierta = "2026-12-08 15:04 +0000";
        let plazo = relay_log::compromiso::PLAZO_SECS;
        let objeto = Some("ticket:T");
        relay_log::compromiso::abrir(&base, "dev-T", "T--1", "PO", abierta, objeto, plazo).unwrap();
        let ahora = relay_core::epoch_of(abierta).unwrap() + plazo;
        let efectos = EfectosMotor::new(&inbox);
        let tickets = std::collections::BTreeSet::from(["T".to_string()]);
        relay_avisos::drenar::pasar_acotado(&base, &inbox, ahora, &efectos, &|_| false, &tickets)
            .unwrap();
        let cierre: Option<String> = base
            .query_row("SELECT cierre FROM compromiso WHERE id = 'T--1'", [], |f| {
                f.get(0)
            })
            .unwrap();
        assert_eq!(cierre, None, "the commitment stays open");
    }

    /// TITULAR-LEE-LA-COLA: neither a claim file left by an ended request,
    /// nor a blocked request, nor a queued review is a dev about to start.
    #[test]
    fn leftover_claims_blocked_requests_and_reviews_are_not_a_queued_dev() {
        let cerrado = json!({"id": "T--1", "ticket": "T", "status": "descartado"});
        let (_dir, inbox) = inbox_con_fila(".delivery", &cerrado);
        std::fs::write(
            inbox.join(".lanzar/T--1.json.claim"),
            json!({"id": "T--1", "ticket": "T", "status": "lanzado"}).to_string(),
        )
        .unwrap();
        assert_eq!(relay_log::queue_at(&inbox).len(), 1, "show_queue lists it");
        assert_eq!(titular(&inbox, "dev-T"), Titular::Terminado);

        for (sufijo, datos) in [
            (".json.blocked", json!({"ticket": "T", "status": "blocked"})),
            (".json", json!({"ticket": "T", "rol": "revisor"})),
        ] {
            let (_dir, inbox) = inbox_con_fila(sufijo, &datos);
            assert_eq!(titular(&inbox, "dev-T"), Titular::Terminado, "{datos}");
        }
    }

    /// TITULAR-LEE-LA-COLA: no launch and no queue is a finished dev; a
    /// queue that cannot be read is not.
    #[test]
    fn an_empty_queue_finishes_the_dev_and_an_unreadable_one_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let inbox = dir.path().join("inbox");
        std::fs::create_dir_all(inbox.join(".lanzar")).unwrap();
        assert_eq!(titular(&inbox, "dev-T"), Titular::Terminado);
        let db = relay_log::ruta_db(&inbox);
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        std::fs::write(&db, "not a database, only text long enough to be read").unwrap();
        assert_eq!(titular(&inbox, "dev-T"), Titular::Existe);
    }
}
