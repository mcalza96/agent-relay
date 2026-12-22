//! lanzador: parte del dominio relay-engine.
//! El motor (relay-engine) se partió por dominio: este módulo
//! declara solo los hijos que viven en este crate.

pub mod aviso;
pub mod comprobar;
pub mod cupo_maquina;
pub mod elegir;
pub mod encolar;
pub mod encolar_reglas;
pub mod extracto;
pub mod llegada;
pub mod pausa;
pub mod preparar;
pub mod real;
pub mod registrar;
pub mod reserva;
pub mod uno;
pub mod vivos;
pub mod waiting;
