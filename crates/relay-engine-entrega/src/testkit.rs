#![forbid(unsafe_code)]
//! Dobles de test del motor: un solo [`MundoFalso`] para las reglas.
//!
//! Cada test sobrescribe solo el campo que mira
//! (`MundoFalso { rojo: true, ..Default::default() }`); los valores por
//! defecto son neutros, así que un mundo recién creado no dispara ninguna
//! regla.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

use relay_engine::avanzar::Falla;
use relay_engine::reglas::Mundo;

/// Mundo falso de las reglas: una respuesta por campo.
pub struct MundoFalso {
    /// Prefijo de argv → respuesta de `relay` (sin match, `Ok("")`).
    pub respuestas: Vec<(String, Result<String, Falla>)>,
    /// Llamadas hechas por las reglas, en orden.
    pub llamadas: Vec<String>,
    /// Respuesta de `sesion_viva`.
    pub vivo: bool,
    /// Respuesta de `dev_ocioso`; `None` cuando el dev no vive.
    pub ocioso: Option<bool>,
    /// Tope de detenido, segundos.
    pub tope_detenido_s: f64,
    /// Tope del gate, segundos.
    pub tope_gate_s: f64,
    /// Tope del cierre tras la entrega, segundos.
    pub tope_cierre_s: f64,
    /// Tope de PR quieta, segundos; `None` deja el del trait.
    pub tope_quieta_s: Option<f64>,
    /// Respuesta de `existe`.
    pub existe: bool,
    /// Celda del ticket en STATUS.
    pub fila: Option<String>,
    /// Conversación de la PR; `None` la rechaza.
    pub conversacion: Option<(Value, Value)>,
    /// Cuántas veces se pidió la conversación.
    pub leidas: Cell<u32>,
    /// Si la PR está abierta; `None` cuando la forja no sabe.
    pub abierta: Option<bool>,
    /// Listado único de PR abiertas del proyecto; `None` deja el default.
    pub prs_abiertas: Option<BTreeSet<u64>>,
    /// Cuántas veces se pidió el listado único.
    pub listados: Cell<usize>,
    /// Head real de la PR.
    pub head: Option<String>,
    /// Filas de firmas.
    pub firmas: Vec<Value>,
    /// Filas del libro del gate; `None` como un libro ilegible.
    pub gates: Option<Vec<Value>>,
    /// Árbol de la fusión con main.
    pub arbol: Option<String>,
    /// `(pr, sha)` de `asegurar`.
    pub asegurada: Option<(u64, String)>,
    /// Comentarios escritos en la PR.
    pub comentarios: Vec<String>,
    /// PRs cerradas.
    pub cerradas: Vec<u64>,
    /// Paradas pedidas a `detener_dev`.
    pub detenidos: Cell<u32>,
    /// La forja rechaza el cierre.
    pub falla_cierre: bool,
    /// PRs que la forja ya tenía fusionadas al cerrar.
    pub merged: BTreeSet<u64>,
    /// Autorización concedida; `None` revienta si una regla la pide.
    pub concedida: Option<Option<String>>,
    /// Respuesta de `trabajo_en_disco`.
    pub trabajo: bool,
    /// Respuesta de `recent_activity`.
    pub actividad: bool,
    /// Respuesta de `gate_rojo`.
    pub rojo: bool,
    /// Respuesta de `gate_verde`.
    pub verde: bool,
    /// Respuesta de `firmado_pr`.
    pub firmado: bool,
    /// Respuesta de `merge_en_cola`.
    pub en_cola: bool,
    /// Heads cuyo diff con main está vacío; `None` deja `diff_vacio` en `None`.
    pub diff_vacio: Option<BTreeSet<String>>,
    /// ¿Se consultó la sesión? (un test prueba que no se consulta)
    pub sesion_consultada: Cell<bool>,
}

impl Default for MundoFalso {
    fn default() -> Self {
        Self {
            respuestas: Vec::new(),
            llamadas: Vec::new(),
            vivo: false,
            ocioso: None,
            tope_detenido_s: 1800.0,
            tope_gate_s: 900.0,
            tope_cierre_s: relay_config::topes::Topes::default().cierre_entrega_s,
            tope_quieta_s: None,
            existe: true,
            fila: None,
            conversacion: None,
            leidas: Cell::new(0),
            abierta: None,
            prs_abiertas: None,
            listados: Cell::new(0),
            head: None,
            firmas: Vec::new(),
            gates: None,
            arbol: None,
            asegurada: None,
            comentarios: Vec::new(),
            cerradas: Vec::new(),
            detenidos: Cell::new(0),
            falla_cierre: false,
            merged: BTreeSet::new(),
            concedida: None,
            trabajo: false,
            actividad: false,
            rojo: false,
            verde: false,
            firmado: false,
            en_cola: false,
            diff_vacio: None,
            sesion_consultada: Cell::new(false),
        }
    }
}

impl Mundo for MundoFalso {
    fn relay(&mut self, args: &[&str]) -> Result<String, Falla> {
        let linea = args.join(" ");
        self.llamadas.push(linea.clone());
        self.respuestas
            .iter()
            .find(|(p, _)| linea.starts_with(p.as_str()))
            .map_or(Ok(String::new()), |(_, r)| r.clone())
    }
    fn sesion_viva(&self, _datos: &Value) -> bool {
        self.sesion_consultada.set(true);
        self.vivo
    }
    fn dev_ocioso(&self, _datos: &Value) -> Option<bool> {
        self.ocioso
    }
    fn tope_detenido_s(&self, _p: &str) -> f64 {
        self.tope_detenido_s
    }
    fn tope_gate_s(&self, _p: &str) -> f64 {
        self.tope_gate_s
    }
    fn tope_cierre_s(&self, _p: &str) -> f64 {
        self.tope_cierre_s
    }
    fn detener_dev(&self, _id: &str, _datos: &Value) -> Result<(), String> {
        self.detenidos.set(self.detenidos.get() + 1);
        Ok(())
    }
    fn tope_quieta_s(&self, _p: &str) -> f64 {
        self.tope_quieta_s.unwrap_or_else(|| {
            relay_engine_base::pr_quieta::tope_s(relay_engine_base::pr_quieta::DEFAULT_QUIETA_MIN)
        })
    }
    fn existe(&self, _d: &str) -> bool {
        self.existe
    }
    fn estado_fila(&self, _e: &Value) -> Option<String> {
        self.fila.clone()
    }
    fn conversacion(&self, _p: &str, _n: &str, _pr: u64) -> Result<(Value, Value), Falla> {
        self.leidas.set(self.leidas.get() + 1);
        self.conversacion
            .clone()
            .ok_or_else(|| Falla::Error("sin datos".into()))
    }
    fn pr_abierta(&self, _p: &str, _pr: u64) -> Option<bool> {
        self.abierta
    }
    fn prs_abiertas(&self, _p: &str) -> Option<BTreeSet<u64>> {
        self.listados.set(self.listados.get() + 1);
        self.prs_abiertas.clone()
    }
    fn head_real(&self, _p: &str, _pr: u64) -> Result<String, Falla> {
        self.head
            .clone()
            .ok_or_else(|| Falla::Error("sin head".into()))
    }
    fn firmas(&self) -> Vec<Value> {
        self.firmas.clone()
    }
    fn filas_gate(&self, _p: &str) -> Option<Vec<Value>> {
        self.gates.clone()
    }
    fn arbol_de_main(&self, _p: &str, _h: &str) -> Option<String> {
        self.arbol.clone()
    }
    fn asegurar(&mut self, nombre: &str, _r: &[(String, Value)]) -> Result<(u64, String), Falla> {
        self.llamadas.push(format!("asegurar {nombre}"));
        self.asegurada
            .clone()
            .ok_or_else(|| Falla::Error("sin PR".into()))
    }
    fn comentar(&mut self, _p: &str, _pr: u64, texto: &str) -> Result<(), Falla> {
        self.comentarios.push(texto.into());
        Ok(())
    }
    fn cerrar_pr(&mut self, _p: &str, pr: u64, comentario: &str) -> Result<(), String> {
        self.cerradas.push(pr);
        self.comentarios.push(comentario.into());
        if self.falla_cierre {
            return Err("gh: red caída".into());
        }
        Ok(())
    }
    fn retirar_pr(&mut self, p: &str, pr: u64, comentario: &str) -> Result<bool, String> {
        if self.merged.contains(&pr) {
            return Ok(false);
        }
        self.cerrar_pr(p, pr, comentario).map(|()| true)
    }
    fn trabajo_en_disco(&self, _entry: &Value, _datos: &Value) -> bool {
        self.trabajo
    }
    fn recent_activity(&self, _entry: &Value, _datos: &Value) -> bool {
        self.actividad
    }
    fn gate_rojo(&self, _p: &str, _pr: u64, _head: &str) -> bool {
        self.rojo
    }
    fn merge_en_cola(&self, _p: &str, _pr: u64, _head: &str) -> bool {
        self.en_cola
    }
    fn gate_verde(&self, _p: &str, _pr: u64, _head: &str) -> bool {
        self.verde
    }
    fn firmado_pr(&self, _pr: u64, _head: &str) -> bool {
        self.firmado
    }
    fn diff_vacio(&self, _p: &str, head: &str) -> Option<bool> {
        self.diff_vacio.as_ref().map(|heads| heads.contains(head))
    }
    fn autorizacion_concedida(
        &mut self,
        _inbox: &Path,
        tipo: &str,
        head: &str,
        _pr: Option<u64>,
    ) -> Option<String> {
        self.llamadas
            .push(format!("autorizacion_concedida {tipo} {head}"));
        match &self.concedida {
            Some(concedida) => concedida.clone(),
            None => panic!("concesión sin programar: setea concedida en MundoFalso"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::MundoFalso;
    use relay_engine::reglas::Mundo;

    /// Un mundo recién creado no dispara ninguna regla: todas las consultas
    /// que encienden una respuesta quedan neutras (falso o `None`).
    #[test]
    fn un_mundo_por_defecto_no_dispara_ninguna_regla() {
        let m = MundoFalso::default();
        let datos = serde_json::json!({});
        assert!(!m.sesion_viva(&datos));
        assert_eq!(m.dev_ocioso(&datos), None);
        assert_eq!(m.detenidos.get(), 0);
        assert!(m.existe("/cualquiera"));
        assert_eq!(m.estado_fila(&datos), None);
        assert_eq!(m.pr_abierta("/p", 1), None);
        assert_eq!(m.prs_abiertas("/p"), None);
        assert_eq!(m.filas_gate("/p"), None);
        assert_eq!(m.arbol_de_main("/p", "h"), None);
        assert_eq!(m.diff_vacio("/p", "h"), None);
        assert!(!m.gate_rojo("/p", 1, "h"));
        assert!(!m.gate_verde("/p", 1, "h"));
        assert!(!m.firmado_pr(1, "h"));
        assert!(!m.merge_en_cola("/p", 1, "h"));
        assert!(!m.trabajo_en_disco(&datos, &datos));
        assert!(!m.recent_activity(&datos, &datos));
        assert_eq!(m.tope_detenido_s("/p"), 1800.0);
        assert_eq!(m.tope_gate_s("/p"), 900.0);
        assert!(m.firmas().is_empty());
        assert_eq!(m.leidas.get(), 0);
    }
}
