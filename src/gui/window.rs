//! Memoria del tamaño de ventana (spec 0004, req. 9): la ventana recuerda su
//! tamaño entre sesiones en el directorio de datos de la app
//! (`ONSET_DATA_DIR` / `Application Support/Onset-Offload`), en su propio
//! `window.json`. Escritura atómica (temp+rename en el mismo directorio, la
//! misma de `config.json`), clamp al tamaño mínimo y tolerancia a basura: un
//! fichero truncado o desconocido lee como «desconocido» y la app arranca con
//! el tamaño por defecto. `config.json` no se toca nunca.

use std::path::Path;

use crate::server::config::atomic_write;

/// Fichero propio del tamaño de ventana, dentro del directorio de datos.
pub(crate) fn window_state_path() -> Option<std::path::PathBuf> {
    Some(crate::branding::data_dir().join("window.json"))
}

/// Clamp al mínimo de la app: un tamaño imposible nunca se pinta ni se
/// guarda en crudo.
pub(crate) fn clamp_window_size(size: [f32; 2]) -> [f32; 2] {
    let min = super::WINDOW_MIN_SIZE;
    [size[0].max(min[0]), size[1].max(min[1])]
}

/// Tamaño recordado, o `None` si no hay fichero, está truncado o los valores
/// no son números finitos positivos.
pub(crate) fn load_window_size(path: &Path) -> Option<[f32; 2]> {
    let raw = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    let width = value.get("width")?.as_f64()? as f32;
    let height = value.get("height")?.as_f64()? as f32;
    if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        return None;
    }
    Some(clamp_window_size([width, height]))
}

/// Guarda el tamaño ya clampado, de forma atómica.
pub(crate) fn save_window_size(path: &Path, size: [f32; 2]) -> std::io::Result<()> {
    let body = serde_json::json!({ "width": size[0], "height": size[1] }).to_string();
    atomic_write(path, body.as_bytes())
}
