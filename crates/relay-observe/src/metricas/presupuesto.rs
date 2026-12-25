//! PRESUPUESTO-TOKENS (part A): tokens per dev intento and per mailbox per day.
//!
//! Read-only. The totals are summed on read from the harness store through
//! the same `LectorTokens` the deployment measures use; nothing is written.
//! A session without a complete trio makes its intento "sin dato": never
//! zero, never estimated (TOKENS-FUENTE-UNICA).

use super::despliegue::{LectorTokens, SesionRegistro};
use super::fuentes::TypedEvent;
use super::{Ventana, SIN};
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// How an intento ended, as far as the typed events say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    Entregado,
    Caido,
    EnCurso,
}

/// Tokens of one intento (all its sessions summed).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tokens {
    pub entrada: i64,
    pub cache: i64,
    pub salida: i64,
}

impl Tokens {
    /// Input plus output: the number the percentiles rank.
    #[must_use]
    pub fn es(self) -> i64 {
        self.entrada + self.salida
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intento {
    pub pedido: String,
    pub estado: Estado,
    pub sesiones: Vec<String>,
    /// `None` = sin dato (some session has no complete trio or another harness).
    pub tokens: Option<Tokens>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiaPm {
    pub buzon: String,
    pub fecha: String,
    pub tokens: Tokens,
}

#[derive(Debug, Default)]
pub struct Informe {
    pub intentos: Vec<Intento>,
    pub pm_dias: Vec<DiaPm>,
}

const ENTREGA: [&str; 7] = [
    "Entregado",
    "ARevision",
    "PrAbierta",
    "Approved",
    "EncoladaMerge",
    "GateTerminado",
    "Cerrado",
];

fn estado(kinds: &[&str]) -> Estado {
    if kinds.contains(&"Descartado") {
        Estado::Caido
    } else if kinds.iter().any(|k| ENTREGA.contains(k)) {
        Estado::Entregado
    } else {
        Estado::EnCurso
    }
}

/// Nearest-rank percentile of a sorted slice (same rule as the other measures).
#[must_use]
pub fn percentil(ordenado: &[i64], q: f64) -> Option<i64> {
    if ordenado.is_empty() {
        return None;
    }
    let n = ordenado.len() as f64;
    let i = ((q * n).ceil() as usize).saturating_sub(1);
    ordenado.get(i.min(ordenado.len() - 1)).copied()
}

fn suma(
    lector: &LectorTokens<'_>,
    sesiones: &[String],
    harnesses: &BTreeMap<String, String>,
) -> Option<Tokens> {
    if sesiones.is_empty() {
        return None;
    }
    let mut t = Tokens {
        entrada: 0,
        cache: 0,
        salida: 0,
    };
    for s in sesiones {
        if harnesses.get(s).is_some_and(|h| h != lector.harness) {
            return None;
        }
        let x = lector.puerto.totales(s)?;
        t.entrada += x.entrada;
        t.cache += x.cache;
        t.salida += x.salida;
    }
    Some(t)
}

/// Builds the report. Pure given its inputs.
#[must_use]
pub fn calcular(
    eventos: &[TypedEvent],
    harnesses: &BTreeMap<String, String>,
    registro: &[SesionRegistro],
    lector: &LectorTokens<'_>,
    v: &Ventana,
) -> Informe {
    let mut por_pedido: BTreeMap<&str, Vec<&TypedEvent>> = BTreeMap::new();
    for e in eventos {
        por_pedido.entry(e.request.as_str()).or_default().push(e);
    }
    let mut intentos = Vec::new();
    for (pedido, evs) in por_pedido {
        let ultimo = evs.iter().filter_map(|e| e.ts).max_by_key(|t| t.utc);
        if !v.dentro(ultimo) {
            continue;
        }
        let kinds: Vec<&str> = evs.iter().map(|e| e.kind.as_str()).collect();
        // Only `Arrancado` sessions are dev sessions (same filter as
        // `sesiones_dev_por_pr`): an `Approved` carries the supervisor's
        // session, of another harness, and must not void the dev sum.
        let mut arrancadas: Vec<String> = Vec::new();
        for e in &evs {
            if e.kind != "Arrancado" {
                continue;
            }
            if let Some(s) = e.sesion.as_deref().filter(|s| !s.is_empty()) {
                if !arrancadas.iter().any(|x| x == s) {
                    arrancadas.push(s.to_string());
                }
            }
        }
        // The synthetic `propio-<pedido>` session (own requests never had
        // a dev) is read by no harness; the prefix predicate is the one
        // `relay-engine` documents, replicated here because
        // `relay-observe` does not depend on it. A pedido whose only
        // `Arrancado` session is that ficticia is not a dev intento.
        let sesiones: Vec<String> = arrancadas
            .iter()
            .filter(|s| !s.starts_with("propio-"))
            .cloned()
            .collect();
        if !arrancadas.is_empty() && sesiones.is_empty() {
            continue;
        }
        let tokens = suma(lector, &sesiones, harnesses);
        intentos.push(Intento {
            pedido: pedido.to_string(),
            estado: estado(&kinds),
            sesiones,
            tokens,
        });
    }
    let mut pm_dias = Vec::new();
    let mut vistos: Vec<(&str, &str)> = Vec::new();
    for r in registro.iter().filter(|r| r.rol == "pm") {
        let Some(buzon) = r.buzon.as_deref() else {
            continue;
        };
        if r.harness != lector.harness || vistos.contains(&(buzon, r.sesion.as_str())) {
            continue;
        }
        vistos.push((buzon, r.sesion.as_str()));
        let (d0, d1) = (v.inicio.dia(), v.fin.dia());
        for dia in d0..=d1 {
            let desde = (dia * 86_400 - i64::from(v.inicio.off)) as f64;
            let Some((e, c, s)) = lector
                .puerto
                .totales_ventana(&r.sesion, desde, desde + 86_400.0)
            else {
                continue;
            };
            if e + c + s == 0 {
                continue;
            }
            let fecha = v.inicio.mas((dia - d0) * 86_400).fecha();
            match pm_dias
                .iter_mut()
                .find(|p: &&mut DiaPm| p.buzon == buzon && p.fecha == fecha)
            {
                Some(p) => {
                    p.tokens.entrada += e;
                    p.tokens.cache += c;
                    p.tokens.salida += s;
                }
                None => pm_dias.push(DiaPm {
                    buzon: buzon.to_string(),
                    fecha,
                    tokens: Tokens {
                        entrada: e,
                        cache: c,
                        salida: s,
                    },
                }),
            }
        }
    }
    pm_dias.sort_by(|a, b| (&a.buzon, &a.fecha).cmp(&(&b.buzon, &b.fecha)));
    Informe { intentos, pm_dias }
}

fn clase(i: &Informe, e: Estado) -> (usize, usize, Vec<i64>) {
    let todos: Vec<&Intento> = i.intentos.iter().filter(|x| x.estado == e).collect();
    let mut v: Vec<i64> = todos
        .iter()
        .filter_map(|x| x.tokens.map(Tokens::es))
        .collect();
    v.sort_unstable();
    (todos.len(), todos.len() - v.len(), v)
}

fn num(x: Option<i64>) -> String {
    x.map_or_else(|| SIN.to_string(), |n| n.to_string())
}

impl Informe {
    #[must_use]
    pub fn render(&self, v: &Ventana) -> String {
        let mut s = format!(
            "presupuesto de tokens ({}), entrada+salida por intento\n",
            v.texto()
        );
        for (nombre, e) in [("entregado", Estado::Entregado), ("caido", Estado::Caido)] {
            let (n, sin, vals) = clase(self, e);
            s += &format!(
                "  {nombre}: {n} intentos, {sin} {SIN}, p50 {} p95 {}\n",
                num(percentil(&vals, 0.5)),
                num(percentil(&vals, 0.95))
            );
        }
        s += "por buzón y día (entrada / caché / salida)\n";
        if self.pm_dias.is_empty() {
            s += &format!("  {SIN}\n");
        }
        for p in &self.pm_dias {
            s += &format!(
                "  {} {}: {} / {} / {}\n",
                p.buzon, p.fecha, p.tokens.entrada, p.tokens.cache, p.tokens.salida
            );
        }
        s
    }

    #[must_use]
    pub fn json(&self) -> Value {
        let cl = |e| {
            let (n, sin, vals) = clase(self, e);
            json!({"intentos": n, "sin_dato": sin, "p50": percentil(&vals, 0.5), "p95": percentil(&vals, 0.95)})
        };
        json!({
            "entregado": cl(Estado::Entregado),
            "caido": cl(Estado::Caido),
            "pm_dias": self.pm_dias.iter().map(|p| json!({
                "buzon": p.buzon, "fecha": p.fecha,
                "entrada": p.tokens.entrada, "cache": p.tokens.cache, "salida": p.tokens.salida,
            })).collect::<Vec<_>>(),
        })
    }
}
