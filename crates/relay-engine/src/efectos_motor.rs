//! The engine's side of the outbox effects a mailbox cannot run (MD-7):
//! role mailboxes come from the project registry, never a fixed `PO`, and
//! the gate verdict becomes the `agent-relay/gate` commit status.

use std::path::Path;

use relay_avisos::compromiso::{Compromiso, Situacion, Titular};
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

impl Ejecutor for EfectosMotor<'_> {
    fn buzon_de_rol(&self, rol: &str) -> Option<String> {
        relay_config::buzon_de_rol_en(self.raiz, rol)
    }

    fn publicar_estado(&self, pedido: &str, head: &str, verde: bool) -> Result<(), String> {
        let proyecto = crate::receipt_base::show(self.raiz, pedido)
            .and_then(|d| d.get("project").cloned())
            .and_then(|v| v.as_str().map(str::to_string))
            .ok_or_else(|| format!("{pedido}: el recibo no nombra su proyecto"))?;
        relay_git::github::estado::publicar(Path::new(&proyecto), head, verde)
    }

    fn detener_sesion(&self, pedido: &str, sesion: &str) -> Result<(), String> {
        // The harness is the receipt's own; the factory resolves it by name.
        let recibo = crate::receipt_base::show(self.raiz, pedido);
        let campo = |k: &str| {
            recibo
                .as_ref()
                .and_then(|d| d.get(k))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let resultado =
            relay_harness::fabrica::detener_de_recibo(&campo("harness"), sesion, pedido);
        // The surface tab is closed too (ORCA-ADAPTER): under a surface the
        // tab, not this process, owns the dev. Idempotent: no tab, nothing
        // happens, and the harness stop above stays the answer.
        let (proyecto, ticket) = (campo("project"), campo("ticket"));
        if !proyecto.is_empty() && !ticket.is_empty() {
            let superficie = crate::avisos_real::config_de(Path::new(&proyecto))
                .superficie_dev()
                .unwrap_or_default();
            match relay_harness::fabrica::superficie_con(&superficie) {
                Ok(Some(sup)) => {
                    if let Err(e) = sup.cerrar(&format!("dev {ticket}")) {
                        eprintln!("[aviso] no se cerró la pestaña dev {ticket}: {e}");
                    }
                }
                Ok(None) => {}
                Err(e) => eprintln!("[aviso] {e}"),
            }
        }
        resultado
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
        pm_de_filas(self.lecturas().filas, ticket)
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
            crate::contexto::proyectos_registrados(casa.as_deref())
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
        if let Ok(exe) = std::env::current_exe() {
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
/// `sin-dev-vivo` (see `motor_real::sesion_viva`): the harness runs this
/// receipt's session right now (`Puerto::estado`, never the shape of the
/// datum). Only `ocupada` on the entry's own harness is alive;
/// `inactiva`/`muerta` are not. An unanswerable harness stays alive
/// (fail closed: a working dev is never declared stopped).
#[must_use]
pub fn sesion_viva(raiz: &Path, datos: &Value) -> bool {
    use relay_core::entorno::Sistema;
    use relay_harness::sesion::Opencode;
    let puerto = crate::lanzador::encolar::PuertoOpencode {
        root: raiz.to_path_buf(),
        opencode: Opencode::del_entorno(&Sistema),
    };
    !matches!(
        crate::reacciones::viveza_de(
            datos,
            Some(&puerto),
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
    let base = crate::receipt_base::base(raiz);
    let ahora = relay_core::entorno::epoch_now();
    relay_log::show_queue(base.as_ref(), raiz)
        .into_iter()
        .any(|e| {
            if ![".json", ".json.claim", ".json.blocked"].contains(&e.suffix.as_str()) {
                return false;
            }
            if e.data.get("ticket").and_then(Value::as_str) != Some(ticket) {
                return false;
            }
            let inicio = relay_core::reloj::epoch_of(&e.ts)
                .map(|s| s as f64)
                .or_else(|| relay_core::tiempo::parsear_iso(&e.ts));
            match inicio {
                Some(i) => ahora - i <= crate::stuck::STUCK_TIMEOUT_S,
                None => true,
            }
        })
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
        .map(|(_, _, c)| crate::proyeccion::estado_escrito(c.get(3).map_or("", String::as_str)))
        .collect();
    if !estados.is_empty() && estados.iter().all(|e| e.as_deref() == Some("dropped")) {
        return Situacion::Hecho("dropped".to_string());
    }
    let recibos = l.recibos;
    let derivada = crate::proyeccion::tickets::derivacion(ticket, recibos, l.diffs, gestion);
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
        .values()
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

/// Every STATUS board row (COMPROMISO-C2): ticket, lane PM if the cell
/// names one (same `PM-` rule as [`pm_del_ticket`]), and the written
/// state normalized through `estado_escrito`. Duplicate rows for one
/// ticket collapse to the first, like every other board reader here.
#[must_use]
pub fn board_rows(raiz: &Path) -> Vec<relay_avisos::drenar::BoardRow> {
    let gestion = raiz.parent().unwrap_or(raiz);
    let en_espera: std::collections::BTreeSet<String> =
        crate::proyeccion::lanzables(&crate::proyeccion::Entrada {
            gestion,
            casa: None,
            ahora_min: None,
            ahora_epoch: None,
            memo_dir: Path::new(""),
            estados: None,
        })
        .into_iter()
        .filter(|f| f.espera_ajena)
        .map(|f| f.ticket)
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
            .filter(|c| c.starts_with("PM-"));
        let state = celdas
            .get(3)
            .and_then(|c| crate::proyeccion::estado_escrito(c))
            .unwrap_or_default();
        rows.push(relay_avisos::drenar::BoardRow {
            waiting: en_espera.contains(&ticket),
            ticket,
            holder,
            state,
        });
    }
    rows
}

/// PM that owns the board row of `ticket` (its `Lane` cell), if any.
#[must_use]
pub fn pm_del_ticket(raiz: &Path, ticket: &str) -> Option<String> {
    let gestion = raiz.parent().unwrap_or(raiz);
    pm_de_filas(&relay_core::status_table::board_rows(gestion), ticket)
}

fn pm_de_filas(filas: &[(String, String, Vec<String>)], ticket: &str) -> Option<String> {
    filas
        .iter()
        .find(|(_, id, _)| id == ticket)
        .and_then(|(_, _, celdas)| celdas.get(1).cloned())
        .map(|c| {
            c.trim()
                .trim_matches(|ch| ch == '*' || ch == ' ')
                .to_string()
        })
        .filter(|c| c.starts_with("PM-"))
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
/// receipt still says launched and whose session the harness sees idle.
fn dev_idle_sin_entrega(raiz: &Path, ticket: &str, l: &Lecturas<'_>) -> bool {
    use crate::destinatario::es_terminal;
    use crate::destinatario_envio::{estado_recibo, sesion_inactiva};
    let procesados = l.procesados;
    l.lanzamientos.iter().any(|p| {
        p.ticket == ticket
            && !p.sesion.is_empty()
            && !procesados.contains(&p.sesion)
            && !es_terminal(&p.estado)
            && !p.id.is_empty()
            && !crate::destinatario_envio::recibo_terminal(raiz, &p.id)
            && matches!(
                estado_recibo(raiz, &p.id).as_deref(),
                Some("lanzado" | "launched" | "launching")
            )
            && sesion_inactiva(&p.sesion)
    })
}

/// No live launch record and no queued request of `ticket`: the dev
/// holder (`dev-<ticket>`) is gone for good.
fn dev_titular_terminado(raiz: &Path, ticket: &str, l: &Lecturas<'_>) -> bool {
    use crate::destinatario::es_terminal;
    let procesados = l.procesados;
    let vivo = l.lanzamientos.iter().any(|p| {
        p.ticket == ticket
            && !p.sesion.is_empty()
            && !procesados.contains(&p.sesion)
            && !es_terminal(&p.estado)
            && (p.id.is_empty() || !crate::destinatario_envio::recibo_terminal(raiz, &p.id))
    });
    if vivo {
        return false;
    }
    // A request still in the launch queue has no launch record yet: its
    // dev has not started, it has not finished either.
    let cola = crate::lanzador::tick::qdir(raiz);
    let Ok(rd) = std::fs::read_dir(&cola) else {
        return true;
    };
    !rd.flatten().any(|entrada| {
        let ruta = entrada.path();
        let nombre = ruta.file_name().unwrap_or_default().to_string_lossy();
        if !(nombre.ends_with(".json") || nombre.ends_with(".json.claim")) {
            return false;
        }
        std::fs::read_to_string(&ruta)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| {
                v.get("ticket")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            })
            .is_some_and(|t| t == ticket)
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
    if buzon.starts_with("PM-") {
        return match crate::destinatario::registro(raiz) {
            Ok(m) if m.is_empty() => true,
            Ok(m) => m.contains_key(buzon),
            Err(_) => true,
        };
    }
    buzon == crate::avisos_real::asistente(raiz)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn board_rows_read_ticket_lane_and_written_state() {
        let dir = tempfile::tempdir().unwrap();
        let gestion = dir.path();
        std::fs::create_dir_all(gestion.join("epic-x")).unwrap();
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
    /// stops nothing and says why.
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
            format!("#!/bin/sh\necho \"$@\" >> '{}'\n", log.display()),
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
        assert!(codex_res.unwrap_err().contains("no soporta interrumpir"));
        assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);
    }
}
