//! Launch motives (`Motivo`): why a ticket cannot launch right now.

#![forbid(unsafe_code)]

/// Why a ticket cannot launch right now; `None` means launchable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Motivo {
    /// The row says «NO lanzar».
    NoLanzar,
    /// A request for the same ticket is still open.
    PedidoAbierto { id: String },
    /// A previous part of the same ticket is not integrated yet.
    ParteAnterior { siguiente: String },
    /// Open dependencies.
    Dependencia { abiertas: Vec<String> },
    /// Dependencies declared in the ticket file but absent from STATUS.
    DependenciaDeclarada { abiertas: Vec<String> },
    /// A pending `espera:` condition (or an invalid one).
    Espera { detalle: String },
    /// A freeze decision covers one of its files.
    Congelado { texto: String },
    /// The ticket is a seed (`estado: semilla`): detail it first.
    Semilla { ticket: String },
    /// A non-first sibling with an empty `Depende` cell.
    HijoSinOrden {
        ticket: String,
        n: usize,
        madre: String,
    },
    /// The machine quota (or fair share) is full.
    SinCupo { texto: String },
}

impl Motivo {
    /// The exact string `board/launchable.py` reports for this motive.
    #[must_use]
    pub fn texto(&self) -> String {
        match self {
            Motivo::NoLanzar => "marca «NO lanzar»".to_string(),
            Motivo::PedidoAbierto { id } => format!("pedido abierto: {id}"),
            Motivo::ParteAnterior { siguiente } => {
                format!("parte anterior sin integrar: {siguiente}")
            }
            Motivo::Dependencia { abiertas } => {
                format!("dependencia abierta: {}", abiertas.join(", "))
            }
            Motivo::DependenciaDeclarada { abiertas } => {
                format!(
                    "dependencia declarada en el ticket: {}",
                    abiertas.join(", ")
                )
            }
            Motivo::Espera { detalle } => detalle.clone(),
            Motivo::Congelado { texto } => texto.clone(),
            Motivo::Semilla { ticket } => format!(
                "{ticket} es semilla: detalla el ticket y borra `estado: semilla` antes de lanzar"
            ),
            Motivo::HijoSinOrden { ticket, n, madre } => format!(
                "{ticket} es hijo {n} de {madre}: declara Depende (al menos el hermano anterior)"
            ),
            Motivo::SinCupo { texto } => texto.clone(),
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::Motivo;

    /// RETIRO-PM-POR-LINEA: la línea es solo agrupación, así que ningún
    /// motivo nombra a un PM. Si un motivo nuevo lo hiciera, un PM retirado
    /// reaparecería en `relay lanzables`.
    #[test]
    fn ningun_motivo_nombra_un_pm() {
        let motivos = [
            Motivo::NoLanzar,
            Motivo::PedidoAbierto {
                id: "T-1--20261220-1".to_string(),
            },
            Motivo::ParteAnterior {
                siguiente: "T-1 (parte 2/2)".to_string(),
            },
            Motivo::Dependencia {
                abiertas: vec!["T-2".to_string()],
            },
            Motivo::DependenciaDeclarada {
                abiertas: vec!["T-3".to_string()],
            },
            Motivo::Espera {
                detalle: "espera: T-4".to_string(),
            },
            Motivo::Congelado {
                texto: "congelado por D-9".to_string(),
            },
            Motivo::Semilla {
                ticket: "T-5".to_string(),
            },
            Motivo::HijoSinOrden {
                ticket: "T-6".to_string(),
                n: 2,
                madre: "T-0".to_string(),
            },
            Motivo::SinCupo {
                texto: "sin cupo".to_string(),
            },
        ];
        for motivo in motivos {
            let texto = motivo.texto();
            assert!(!texto.contains("PM-"), "{motivo:?} nombra un PM: {texto}");
        }
    }
}
