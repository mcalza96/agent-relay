//! Merge alarms (RUST-66 B): ports `alarma_infra_interrumpida` and
//! `alarma_merge_rojo` from `scripts/worktree/approvals.py`. One notice per
//! fact (`ruteo` key `merge · PR n · head · outcome`); a red that main
//! already has waits or goes back to the queue without asking anyone.
//! Git, attribution and the status line come in through [`Mundo`].

use relay_avisos::envio::{self, Entorno, Envio};
use relay_gate::cola::Entrada;
use relay_gate::{atribucion, cola_io, cola_reintento};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// What an alarm needs from outside: routing, git, attribution, the line.
pub trait Mundo {
    fn entorno(&self) -> &dyn Entorno;
    /// Gestion root of the row's project.
    fn gestion(&self, p: &Entrada) -> PathBuf;
    /// `(veredicto, razón, base)` of the named tests over the gate base.
    fn atribuir(&self, p: &Entrada, tests: &[String]) -> (String, String, String);
    /// Current main sha of the project, if it reads.
    fn main_actual(&self, p: &Entrada) -> Option<String>;
    /// The gate status line of the row.
    fn linea(&self, p: &Entrada) -> String;
    /// Wake the queue drainer after a row changed.
    fn despertar_cola(&self, gestion: &Path);
    fn ahora(&self) -> (f64, String);
}

fn resto<'a>(p: &'a Entrada, k: &str) -> Option<&'a str> {
    p.resto
        .get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn primera(texto: &str, vacio: &str) -> String {
    texto
        .trim()
        .lines()
        .next()
        .filter(|l| !l.is_empty())
        .unwrap_or(vacio)
        .to_string()
}

fn head_de(p: &Entrada) -> String {
    p.head
        .clone()
        .filter(|h| !h.is_empty())
        .or_else(|| p.sha.clone().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "head sin fijar".to_string())
}

/// `ruteo.hecho_merge` with Python's `PR None` for a row without PR.
fn clave(pr: Option<u64>, head: &str, desenlace: &str) -> (String, String, String) {
    let objeto = pr.map_or_else(|| "PR None".to_string(), |n| format!("PR {n}"));
    ("merge".into(), objeto, format!("{head} · {desenlace}"))
}

fn anotar(root: &Path, (h, o, hd): &(String, String, String)) -> Result<(), String> {
    let mut fila = Map::new();
    fila.insert("clase".into(), Value::from(h.as_str()));
    fila.insert("objeto".into(), Value::from(o.as_str()));
    fila.insert("head".into(), Value::from(hd.as_str()));
    envio::escribir_hechos(root, |mut filas| {
        filas.push(fila);
        filas
    })
}

/// No JUnit (infrastructure): one notice to the PO, no signature, no return.
pub fn alarma_infra_interrumpida(
    root: &Path,
    p: &Entrada,
    causa: &str,
    e: &dyn Entorno,
) -> Result<Option<String>, String> {
    let k = clave(p.pr, &head_de(p), "interrumpido");
    if envio::hecho_enviado(root, &k.0, &k.1, &k.2) {
        return Ok(None);
    }
    let texto = format!(
        "[aviso] interrumpido por infraestructura, reintentado: {}; sin firma ni devolución al PM",
        primera(causa, "sin causa")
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

/// A red merge notices once per fact. A red main already has waits (same
/// main) or goes back to the queue (main moved); anything else reaches the
/// PM, the PO and, for locks or the frontier, the authorization holder.
pub fn alarma_merge_rojo(
    root: &Path,
    p: &Entrada,
    estado: &str,
    detalle: &str,
    m: &dyn Mundo,
) -> Result<Option<String>, String> {
    let e = m.entorno();
    let head = head_de(p);
    let primera_l = primera(detalle, "falló sin detalle");
    let k = clave(p.pr, &head, &primera_l);
    let visto = || envio::hecho_enviado(root, &k.0, &k.1, &k.2);
    if visto() {
        return Ok(None);
    }
    let ticket = Some(p.id.as_str());
    let mut nota = String::new();
    if estado == "rojo" {
        let tests = atribucion::tests_del_detalle(detalle);
        let (veredicto, razon, main) = if cola_reintento::proyecto(p).is_empty() {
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
            let (ts, iso) = m.ahora();
            if avanzado {
                cola_reintento::reencolar_rojo_de_base(&gest, &p.id, &actual, ts, &iso)
                    .map_err(|x| x.to_string())?;
            } else if cola_io::wait(&gest, &p.id, &main, tests.clone(), &iso)
                .map_err(|x| x.to_string())?
            {
                m.despertar_cola(&gest);
            }
            let cola = if avanzado {
                "main avanzó y la PR vuelve a la cola"
            } else {
                "la PR espera el arreglo y no se devuelve"
            };
            let nombres = tests.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
            let corto: String = main.chars().take(12).collect();
            let texto = format!(
                "[bloqueo] main rojo: rojo de base, reencolado — {}, main {corto} ya falla esos \
tests; {cola}, sin pedir nada al PM ni al PO.",
                if nombres.is_empty() { &razon } else { &nombres }
            );
            let objeto = format!("main-rojo:{main}");
            envio::enviar(
                root,
                &Envio {
                    clase: "estado",
                    remitente: "mergear",
                    texto: &texto,
                    ticket,
                    pr: p.pr,
                    objeto: Some(&objeto),
                    ..Envio::default()
                },
                e,
            )?;
            anotar(root, &k)?;
            return Ok(Some(texto));
        }
        nota = if veredicto == atribucion::PR_ROJO {
            " · falla solo con tu PR".to_string()
        } else {
            let r = if razon.is_empty() {
                "sin razón declarada"
            } else {
                &razon
            };
            format!(" · atribución: no concluyente ({r})")
        };
    }
    let origen = if p.resto.get("merge_auto").and_then(Value::as_bool) == Some(true) {
        "merge_auto"
    } else {
        "mergear"
    };
    let pr_txt = p.pr.map_or_else(|| "None".to_string(), |n| n.to_string());
    let mut texto = format!(
        "[bloqueo] merge del PR #{pr_txt} sobre {head}: {primera_l}. Origen {origen}, terminó \
{estado}; la firma quedó registrada y el merge no se completó."
    );
    let mut con_estado = p.clone();
    con_estado.estado = estado.to_string();
    texto += &format!(" · {}{nota}", m.linea(&con_estado));
    let bajo = primera_l.to_lowercase();
    let con_autorizacion = bajo.contains("candado") || bajo.contains("frontera");
    let pm = p
        .quien
        .as_deref()
        .filter(|q| !q.is_empty())
        .or_else(|| resto(p, "pm"));
    let clave_envio =
        |clase: &'static str, texto: &str, pm: Option<&str>| -> Result<Option<String>, String> {
            envio::enviar(
                root,
                &Envio {
                    clase,
                    remitente: "mergear",
                    texto,
                    ticket,
                    pr: p.pr,
                    pm,
                    hecho: Some(&k.0),
                    objeto: Some(&k.1),
                    head: Some(&k.2),
                },
                e,
            )
        };
    if con_autorizacion {
        let mid = clave_envio("autorizacion", &texto, None)?;
        texto += &format!(
            " Pide autorización con `mergear --pr {pr_txt} --candados-ok \"<motivo>\"` ({}).",
            mid.as_deref().unwrap_or("sin id de autorización")
        );
    }
    clave_envio("tecnico", &texto, pm)?;
    if !con_autorizacion {
        envio::enviar(
            root,
            &Envio {
                clase: "estado",
                remitente: "mergear",
                texto: &texto,
                ticket,
                pr: p.pr,
                ..Envio::default()
            },
            e,
        )?;
    }
    if !visto() {
        anotar(root, &k)?;
    }
    Ok(Some(texto))
}
