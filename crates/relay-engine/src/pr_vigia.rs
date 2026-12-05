//! Vigía de PR mergeada (RUST-63): un trabajo del motor consulta GitHub
//! con backoff y presupuesto de llamadas, y emite `Mergeado { sha }`.
//!
//! Puerta del `gh` de Python (`worktree/pr_watch.py`, `worktree/merged_pr.py`):
//! la sonda (`gh pr view`) y el `fetch` de confirmación los aporta el
//! llamador; la decisión vive aquí, pura sobre la vista inyectada. La forja
//! es un trait inyectable ([`Forja`]) y el `git` de confirmación es el común
//! (`relay_git::Git`, con su doble `FalsoGit`): nada de `std::env`, reloj
//! real ni procesos fuera de los traits.
//!
//! No se porta `_merge_sha` (muerta, `MODULOS.md` §1.5).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use relay_core::ids::{NumeroPr, PedidoId, Sha};
use relay_git::Git;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Consultas `gh` por pasada cuando el llamador no dice otra cosa: con el
/// doble de forja, 100 PRs abiertas cuestan como máximo una por PR (criterio 1).
pub const TOPE_CONSULTAS: usize = 100;

/// Turnos de silencio tras un fallo transitorio (cuota de `gh` agotada,
/// GH-CUOTA): la pasada se detiene y no consulta hasta que pasa la espera.
pub const ESPERA_TRANSITORIO: u64 = 5;

/// Estado de la PR según `gh pr view --json state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstadoPr {
    /// Abierta contra su base.
    Abierta,
    /// Entró a su base.
    Mergeada,
    /// Cerrada sin merge.
    Cerrada,
}

impl EstadoPr {
    /// Traduce el `state` de `gh`; lo desconocido es duda (`None`).
    #[must_use]
    pub fn de(valor: &str) -> Option<Self> {
        match valor {
            "OPEN" => Some(Self::Abierta),
            "MERGED" => Some(Self::Mergeada),
            "CLOSED" => Some(Self::Cerrada),
            _ => None,
        }
    }
}

/// Vista mínima de una PR para el veredicto: lo que `ya_mergeada` lee del
/// `pr view` (`state`, `headRefOid`, `mergeCommit.oid`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VistaPr {
    /// Estado observado.
    pub estado: EstadoPr,
    /// Head visto (`headRefOid`).
    pub cabeza: String,
    /// Oid del merge (`mergeCommit.oid`), ausente si `gh` no lo trae.
    pub fusion: Option<String>,
}

impl VistaPr {
    /// Arma la vista desde el dict crudo de `gh`; la forma rara es duda.
    #[must_use]
    pub fn de_json(valor: &serde_json::Value) -> Option<Self> {
        let mapa = valor.as_object()?;
        let estado = EstadoPr::de(mapa.get("state")?.as_str()?)?;
        let cabeza = mapa.get("headRefOid")?.as_str()?.to_string();
        let fusion = mapa
            .get("mergeCommit")
            .and_then(serde_json::Value::as_object)
            .and_then(|m| m.get("oid"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        Some(Self {
            estado,
            cabeza,
            fusion,
        })
    }
}

/// Lo que falló al consultar la forja.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErrorForja {
    /// Cuota agotada o red caída: backoff, la pasada se detiene y reintenta
    /// cuando pasa la espera (GH-CUOTA).
    #[error("forja transitoria: {0}")]
    Transitorio(String),
    /// Respuesta ilegible: fail-closed solo para esa PR, la pasada sigue.
    #[error("forja dura: {0}")]
    Duro(String),
}

/// Puerto de forja: una vista por PR y pasada, como `ya_mergeada` (una sola
/// consulta `pr view` por PR durante la pasada, cacheada por el llamador).
pub trait Forja {
    /// Vista observada de la PR; el doble cuenta cada llamada (criterio 1).
    fn vista(&mut self, pr: NumeroPr) -> Result<VistaPr, ErrorForja>;
}

/// Una entrega vigilada: su PR registrada y los heads que autorizan el
/// cierre (el entregado y el `pr_head`, como `_esperados_cierre`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vigilado {
    /// Pedido dueño de la entrega.
    pub pedido: PedidoId,
    /// PR registrada de la entrega.
    pub pr: NumeroPr,
    /// Heads conocidos que autorizan el merge.
    pub cabezas: Vec<Sha>,
    /// Repo donde confirmar el ancestro (`fetch` + `merge-base`).
    pub repo: std::path::PathBuf,
}

/// Detección: la PR entró a main con un head conocido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mergeado {
    /// Pedido dueño de la entrega.
    pub pedido: PedidoId,
    /// PR mergeada.
    pub pr: NumeroPr,
    /// Oid del merge (`mergeCommit.oid`).
    pub sha: Sha,
}

/// Veredicto puro sobre la vista: el `oid` del merge si la PR está MERGED
/// con un head conocido y un oid válido; `None` ante cualquier duda
/// (fail-closed, como `ya_mergeada`: estado, head y oid, sin inventar).
///
/// El ancestro `git` lo confirma el llamador (`tick` lo hace con el `Git`
/// inyectado; el puente `pr.mergeada` lo deja al Python que conserva el
/// `fetch`, igual que `origin.py` deja la sonda en el llamador).
#[must_use]
pub fn veredicto(vista: &VistaPr, cabezas: &[Sha]) -> Option<Sha> {
    if vista.estado != EstadoPr::Mergeada {
        return None;
    }
    let cabeza = Sha::nuevo(vista.cabeza.clone()).ok()?;
    if !cabezas.contains(&cabeza) {
        return None;
    }
    Sha::nuevo(vista.fusion.clone()?).ok()
}

/// Lo que hizo una pasada del vigía.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Salida {
    /// PRs detectadas mergeadas en esta pasada.
    pub mergeados: Vec<Mergeado>,
    /// Consultas a la forja en esta pasada (criterio 1).
    pub consultas: usize,
}

/// Memoria persistida del vigía: lo emitido no se reconsulta ni tras
/// reiniciar (como el `notified` de `scan`), más el backoff y el cursor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Memoria {
    #[serde(default)]
    emitidas: Vec<u64>,
    #[serde(default)]
    reintento_en: u64,
    #[serde(default)]
    inicio: usize,
}

/// El trabajo del motor: vigila PRs registradas con presupuesto y backoff.
#[derive(Debug)]
pub struct Vigia {
    /// Tope de consultas `gh` por pasada.
    presupuesto: usize,
    /// Turnos de silencio tras un fallo transitorio.
    espera: u64,
    /// PRs ya emitidas: no se reconsultan jamás.
    emitidas: HashSet<u64>,
    /// Primer turno que vuelve a consultar tras un transitorio.
    reintento_en: u64,
    /// Cursor rotativo: la pasada siguiente retoma donde cortó el tope.
    inicio: usize,
}

impl Vigia {
    /// Vigía nuevo con su presupuesto y su espera.
    #[must_use]
    pub fn nuevo(presupuesto: usize, espera: u64) -> Self {
        Self {
            presupuesto,
            espera,
            emitidas: HashSet::new(),
            reintento_en: 0,
            inicio: 0,
        }
    }

    /// Carga la memoria (lo emitido, el backoff, el cursor); lo ausente o
    /// corrupto es un vigía nuevo, nunca un error.
    #[must_use]
    pub fn cargar(camino: &Path, presupuesto: usize, espera: u64) -> Self {
        let mut vigia = Self::nuevo(presupuesto, espera);
        let Ok(texto) = std::fs::read_to_string(camino) else {
            return vigia;
        };
        if let Ok(memoria) = serde_json::from_str::<Memoria>(&texto) {
            vigia.emitidas = memoria.emitidas.into_iter().collect();
            vigia.reintento_en = memoria.reintento_en;
            vigia.inicio = memoria.inicio;
        }
        vigia
    }

    /// Guarda la memoria de forma atómica (temporal más renombre).
    pub fn guardar(&self, camino: &Path) -> Result<(), String> {
        let mut emitidas: Vec<u64> = self.emitidas.iter().copied().collect();
        emitidas.sort_unstable();
        let memoria = Memoria {
            emitidas,
            reintento_en: self.reintento_en,
            inicio: self.inicio,
        };
        let texto = serde_json::to_string(&memoria).map_err(|e| e.to_string())?;
        if let Some(padre) = camino.parent() {
            std::fs::create_dir_all(padre).map_err(|e| e.to_string())?;
        }
        let tmp = camino.with_extension("tmp");
        std::fs::write(&tmp, texto).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, camino).map_err(|e| e.to_string())
    }

    /// Una pasada: como máximo una consulta por PR (criterio 1). La PR ya
    /// emitida no se reconsulta; el fallo transitorio detiene la pasada con
    /// backoff; el fallo duro o la duda es fail-closed solo para esa PR.
    pub fn tick<F: Forja>(
        &mut self,
        turno: u64,
        vigilados: &[Vigilado],
        forja: &mut F,
        git: &impl Git,
        base: &str,
    ) -> Salida {
        let mut salida = Salida::default();
        if turno < self.reintento_en || self.presupuesto == 0 {
            return salida;
        }
        let total = vigilados.len();
        if total == 0 {
            return salida;
        }
        let mut vistos: HashSet<u64> = HashSet::new();
        let mut traidos: HashMap<&Path, Option<String>> = HashMap::new();
        let mut visitados = 0;
        for paso in 0..total {
            if salida.consultas >= self.presupuesto {
                break;
            }
            let vigilado = &vigilados[(self.inicio + paso) % total];
            visitados += 1;
            let numero = vigilado.pr.get();
            if self.emitidas.contains(&numero) || !vistos.insert(numero) {
                continue;
            }
            let vista = match forja.vista(vigilado.pr) {
                Ok(vista) => vista,
                Err(ErrorForja::Transitorio(_)) => {
                    salida.consultas += 1;
                    self.reintento_en = turno.saturating_add(self.espera).max(turno + 1);
                    break;
                }
                Err(ErrorForja::Duro(_)) => {
                    salida.consultas += 1;
                    continue;
                }
            };
            salida.consultas += 1;
            let Some(fusion) = veredicto(&vista, &vigilado.cabezas) else {
                continue;
            };
            if !traidos.contains_key(vigilado.repo.as_path()) {
                let main = self.traer(git, &vigilado.repo, base);
                traidos.insert(vigilado.repo.as_path(), main);
            }
            let Some(main) = traidos
                .get(vigilado.repo.as_path())
                .and_then(Option::as_ref)
            else {
                continue;
            };
            if git
                .correr(
                    &vigilado.repo,
                    &[
                        "merge-base",
                        "--is-ancestor",
                        vista.cabeza.as_str(),
                        main.as_str(),
                    ],
                )
                .is_err()
            {
                continue;
            }
            self.emitidas.insert(numero);
            salida.mergeados.push(Mergeado {
                pedido: vigilado.pedido.clone(),
                pr: vigilado.pr,
                sha: fusion,
            });
        }
        self.inicio = (self.inicio + visitados) % total;
        salida
    }

    /// `fetch` perezoso de la pasada más el main actual; `None` ante
    /// cualquier duda (el `fetch` caído deja toda la pasada sin emitir).
    fn traer(&self, git: &impl Git, repo: &Path, base: &str) -> Option<String> {
        git.correr(repo, &["fetch", "origin", base]).ok()?;
        let referencia = format!("refs/remotes/origin/{base}");
        let main = git.correr(repo, &["rev-parse", referencia.as_str()]).ok()?;
        let primera = main.lines().next().unwrap_or("").trim();
        if primera.is_empty() {
            return None;
        }
        Some(primera.to_string())
    }
}
