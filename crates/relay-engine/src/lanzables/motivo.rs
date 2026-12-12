//! Launch motives (`Motivo`): why a ticket cannot launch right now.

#![forbid(unsafe_code)]

/// Why a ticket cannot launch right now; `None` means launchable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Motivo {
    /// The row says «NO lanzar».
    NoLanzar,
    /// A request for the same ticket is still open.
    PedidoAbierto { id: String },
    /// No owning PM for the lane.
    SinPm,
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
    /// Its files clash across several open lines.
    SolapeLineas { lineas: Vec<String> },
    /// Its files clash inside one open line (or with no line at all).
    EsperaEnLinea {
        ticket: String,
        linea: Option<String>,
    },
    /// The clashing line already holds five integrated requests.
    LineaLlena { linea: String },
    /// No files declared.
    SinArchivos,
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
            Motivo::SinPm => "sin PM dueño para la lane".to_string(),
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
            Motivo::SolapeLineas { lineas } => {
                format!("solapa en líneas abiertas {}", lineas.join(", "))
            }
            Motivo::EsperaEnLinea { ticket, linea } => match linea {
                None => format!("espera a {ticket}"),
                Some(nombre) => format!("espera a {ticket} en la línea {nombre}"),
            },
            Motivo::LineaLlena { linea } => format!("línea {linea} llena"),
            Motivo::SinArchivos => "sin archivos declarados".to_string(),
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
