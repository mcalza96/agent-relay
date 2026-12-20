//! Measure 14: the supervisor path (epic-supervisor-unico).
//!
//! The event log and the send-key store are the only sources. An escalation
//! is one `Escalated` event; it resolves with the supervisor's
//! `Approved`/`Devuelto` or a discard, merge or close of the order. A merged
//! order that never escalated should have cost the supervisor nothing: every
//! message reserved for the `po` mailbox under its order id is counted, and
//! the target is zero. Read-only.

use std::collections::BTreeSet;
use std::path::Path;

use relay_config::proyecto::ProyectoConfig;

use super::fecha::Ts;
use super::{p50_p90, Medida, Unidad, SIN};

const SOURCE: &str =
    "eventos.db: Escalated/Approved/Devuelto/Descartado/Mergeada/Cerrado y buzon_claves del buzón po";

/// Everything measure 14 reads.
#[derive(Debug, Clone, Default)]
pub struct Fuente {
    /// Every escalation with the act that resolved it, if any.
    pub escaladas: Vec<relay_log::consultas::Escalada>,
    /// Merged orders that never escalated.
    pub sin_escalar: Vec<String>,
    /// Messages reserved for the supervisor mailbox under those orders.
    pub mensajes_al_supervisor: usize,
    /// Whether `inbox/.relay/eventos.db` exists.
    pub db: bool,
}

impl Fuente {
    /// Reads `gestion`'s event log and the `po` mailbox of `repo`.
    pub fn leer(gestion: &Path, repo: Option<&Path>) -> Fuente {
        let inbox = gestion.join("inbox");
        let Some(base) = relay_log::connect_if_present(&relay_log::ruta_db(&inbox)) else {
            return Fuente::default();
        };
        let escaladas = relay_log::consultas::escaladas(&base);
        let escalados: BTreeSet<&str> = escaladas.iter().map(|e| e.pedido.as_str()).collect();
        let sin_escalar: Vec<String> = relay_log::consultas::mergeados(&base)
            .into_iter()
            .filter(|p| !escalados.contains(p.as_str()))
            .collect();
        let po = {
            let proyecto = repo
                .and_then(|r| relay_config::proyecto::leer(r).ok())
                .unwrap_or_else(ProyectoConfig::vacia);
            let roles = relay_config::roles_efectivos_en(&proyecto, gestion);
            relay_config::roles::buzon_de_rol(&roles, "po").map(str::to_string)
        };
        let mut mensajes_al_supervisor = 0;
        for pedido in &sin_escalar {
            let Ok(claves) = relay_log::buzon::claves_con_prefijo(&base, &format!("{pedido}:"))
            else {
                continue;
            };
            mensajes_al_supervisor += claves
                .iter()
                .filter(|(_, buzon, _)| Some(buzon.as_str()) == po.as_deref())
                .count();
        }
        Fuente {
            escaladas,
            sin_escalar,
            mensajes_al_supervisor,
            db: true,
        }
    }
}

/// Minutes between an escalation and its resolution, for the resolved ones.
fn latencias(escaladas: &[relay_log::consultas::Escalada]) -> Vec<f64> {
    escaladas
        .iter()
        .filter_map(|e| {
            let ini = Ts::parse(&e.escalado);
            let fin = e.resuelto.as_deref().and_then(Ts::parse);
            Ts::horas(ini, fin).map(|h| h * 60.0)
        })
        .filter(|m| *m >= 0.0)
        .collect()
}

/// The rows of measure 14.
pub fn measures(f: &Fuente) -> Vec<Medida> {
    let row = |nombre: &str, valor: String, denominador: String| Medida {
        nombre: nombre.to_string(),
        valor,
        fuente: SOURCE.to_string(),
        denominador,
        desde: SIN.to_string(),
    };
    if !f.db {
        return vec![row(
            "14. Supervisor",
            format!("{SIN}: sin inbox/.relay/eventos.db"),
            SIN.to_string(),
        )];
    }
    let resolved = f.escaladas.iter().filter(|e| e.resuelto.is_some()).count();
    vec![
        row(
            "14a. Supervisor: mensajes por pedido mergeado sin Escalated",
            format!(
                "{} mensajes en {} pedidos mergeados sin escalar (meta 0)",
                f.mensajes_al_supervisor,
                f.sin_escalar.len()
            ),
            "buzon_claves del buzón po con el id del pedido, sobre pedidos con Mergeada y sin \
             Escalated"
                .to_string(),
        ),
        row(
            "14b. Supervisor: escalamiento → resolución",
            p50_p90(&latencias(&f.escaladas), Unidad::Minutos),
            format!(
                "Escalated → primera Approved(supervisor)/Devuelto(supervisor)/Descartado/\
                 Mergeada/Cerrado posterior del pedido; {resolved} de {} escalamientos \
                 resueltos",
                f.escaladas.len()
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn escalada(pedido: &str, ini: &str, fin: Option<&str>) -> relay_log::consultas::Escalada {
        relay_log::consultas::Escalada {
            pedido: pedido.to_string(),
            escalado: ini.to_string(),
            resuelto: fin.map(str::to_string),
        }
    }

    /// The read side: merged orders that escalated are out; the messages
    /// counted are only the supervisor mailbox's under the remaining orders.
    #[test]
    #[allow(clippy::unwrap_used)]
    fn reads_merged_without_escalation_and_their_supervisor_messages() {
        let d = tempfile::tempdir().unwrap();
        let gestion = d.path();
        let inbox = gestion.join("inbox");
        std::fs::create_dir_all(&inbox).unwrap();
        let base = relay_log::conectar(&relay_log::ruta_db(&inbox)).unwrap();
        let mut n = 0;
        let mut evento = |pedido: &str, tipo: &str, datos: &str, ts: &str| {
            n += 1;
            base.execute(
                "INSERT INTO eventos(pedido, tipo, datos, actor, ts, origen) \
                 VALUES(?1, ?2, ?3, 'test', ?4, ?5)",
                rusqlite::params![pedido, tipo, datos, ts, format!("origen-{n}")],
            )
            .unwrap();
        };
        evento(
            "P-1",
            "Mergeada",
            r#"{"Mergeada":{}}"#,
            "2026-12-19T00:10:00Z",
        );
        evento(
            "P-2",
            "Mergeada",
            r#"{"Mergeada":{}}"#,
            "2026-12-19T00:20:00Z",
        );
        evento(
            "P-2",
            "Escalated",
            r#"{"Escalated":{"class":"gate_red"}}"#,
            "2026-12-19T00:30:00Z",
        );
        let clave = |texto: &str, buzon: &str, id: &str| {
            base.execute(
                "INSERT INTO buzon_claves(clave, buzon, id) VALUES(?1, ?2, ?3)",
                rusqlite::params![texto, buzon, id],
            )
            .unwrap();
        };
        // Counted: the supervisor mailbox under the non-escalated order.
        clave("P-1:aviso:PO", "PO", "M-1");
        // Not counted: an escalated order, another mailbox, another order.
        clave("P-2:mensaje:PO", "PO", "M-2");
        clave("P-1:aviso:PM-x", "PM-x", "M-3");
        clave("P-9:aviso:PO", "PO", "M-4");
        let f = Fuente::leer(gestion, None);
        assert!(f.db);
        assert_eq!(f.sin_escalar, vec!["P-1".to_string()]);
        assert_eq!(f.mensajes_al_supervisor, 1);
    }

    #[test]
    fn escalation_latency_is_p50_p90_of_the_resolved_ones() {
        let f = Fuente {
            escaladas: vec![
                escalada("P-1", "2026-12-19T00:00:00Z", Some("2026-12-19T00:10:00Z")),
                escalada("P-2", "2026-12-19T00:00:00Z", Some("2026-12-19T00:30:00Z")),
                escalada("P-3", "2026-12-19T00:00:00Z", None),
            ],
            sin_escalar: vec!["P-4".to_string(), "P-5".to_string()],
            mensajes_al_supervisor: 0,
            db: true,
        };
        let ms = measures(&f);
        assert_eq!(ms.len(), 2);
        assert!(
            ms[0].valor.contains("0 mensajes en 2 pedidos"),
            "{}",
            ms[0].valor
        );
        assert!(ms[1].valor.contains("p50 10.0 min"), "{}", ms[1].valor);
        assert!(ms[1].valor.contains("n=2"), "{}", ms[1].valor);
    }

    #[test]
    fn without_a_store_the_measure_says_so() {
        let ms = measures(&Fuente::default());
        assert_eq!(ms.len(), 1);
        assert!(ms[0].valor.contains(SIN), "{}", ms[0].valor);
    }
}
