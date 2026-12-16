//! atomicidad de clip multi-formato. Un "clip" de camara es una
//! unidad real (essence + sidecars), no un archivo suelto: RED agrupa los
//! `.R3D` con spanning dentro de su carpeta `.RDC`, Sony/ARRI/Canon emparejan
//! el XML de clip, BRAW viaja solo (con `.sidecar` opcional de Resolve).
//!
//! Punto de agrupacion UNICO: `group_clips` es la unica funcion que agrupa;
//! report/sync/verify la consumen a ella para que la vista de clips no pueda
//! divergir entre capas (mismo principio anti-drift que `common::collect_files`
//! documenta para la lista plana). La COPIA no cambia: `collect_files` sigue
//! siendo byte-a-byte de todo, sin depender de este modulo.
//!
//! "Clip incompleto" es AVISO, nunca bloquea el Card Release Gate (decision
//! registrada en ): el caso peligroso — sidecar presente
//! en origen pero ausente en destino — ya bloquea hoy como MISSING por
//! archivo; esto cubre el caso informativo de un sidecar que la camara nunca
//! escribio. Regla de convencion por roll: el XML solo se considera esperado
//! si al menos otro clip del MISMO roll lo tiene (cero ruido con firmwares
//! que no producen XML).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::common::{collect_files, SONY_AUX_DIRS};

/// Unidad atomica de camara: uno o mas archivos de essence (spanning) mas los
/// sidecars que forman parte del clip. `essence[0]` es el segmento primario.
#[derive(Debug, Clone)]
pub struct ClipGroup {
    /// Identificador estable del clip (stem o nombre de carpeta `.RDC`).
    pub id: String,
    pub essence: Vec<PathBuf>,
    pub sidecars: Vec<PathBuf>,
    /// Sidecars esperados por convencion del roll que no aparecieron
    /// (nombres de archivo). Vacio = clip completo.
    pub missing_sidecars: Vec<String>,
}

/// Adapter por fabricante. `detect` decide si el
/// directorio es de este vendor; `clips` agrupa los archivos que reconoce.
pub trait ClipAdapter {
    fn detect(&self, files: &[PathBuf]) -> bool;
    fn clips(&self, files: &[PathBuf]) -> Vec<ClipGroup>;
    /// true = el sidecar XML es obligatorio SOLO si otro clip del roll lo
    /// tiene (Sony/ARRI/Canon). false = siempre opcional (RED RMD, BRAW).
    fn sidecar_expected_by_roll_convention(&self) -> bool {
        false
    }
}

fn ext_lower(path: &Path) -> String {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

fn stem_of(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Candidatos de XML de clip junto al essence, en el MISMO orden que
/// `report.rs::sidecar_xml` usa hoy para Sony ({stem}M01.XML, {stem}.XML,
/// {stem}.xml) — sin regresion del caso ya implementado.
fn xml_sidecar(path: &Path) -> Option<PathBuf> {
    let stem = stem_of(path);
    [
        path.with_file_name(format!("{stem}M01.XML")),
        path.with_file_name(format!("{stem}.XML")),
        path.with_file_name(format!("{stem}.xml")),
    ]
    .into_iter()
    .find(|c| c.exists())
}

/// Agrupa cada essence con su XML por stem. Compartido por Sony/ARRI/Canon.
fn stem_xml_groups(files: &[PathBuf], essence_exts: &[&str]) -> Vec<ClipGroup> {
    files
        .iter()
        .filter(|p| essence_exts.contains(&ext_lower(p).as_str()))
        .map(|p| {
            let sidecars: Vec<PathBuf> = xml_sidecar(p).into_iter().collect();
            ClipGroup {
                id: stem_of(p),
                essence: vec![p.clone()],
                sidecars,
                missing_sidecars: Vec::new(),
            }
        })
        .collect()
}

/// Sony XDROOT: firma fuerte `*M01.XML` (o carpeta XDROOT en la ruta).
struct SonyAdapter;

impl ClipAdapter for SonyAdapter {
    fn detect(&self, files: &[PathBuf]) -> bool {
        files.iter().any(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().to_uppercase());
            name.map(|n| n.ends_with("M01.XML")).unwrap_or(false)
                || p.components().any(|c| {
                    c.as_os_str()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("XDROOT")
                })
        })
    }

    fn clips(&self, files: &[PathBuf]) -> Vec<ClipGroup> {
        stem_xml_groups(files, &[".mp4", ".mxf", ".mov"])
    }

    fn sidecar_expected_by_roll_convention(&self) -> bool {
        true
    }
}

/// RED: la carpeta `.RDC` es el clip; los `.R3D` de spanning dentro son un
/// solo grupo y el `.RMD` es sidecar SIEMPRE opcional. Un `.R3D` suelto sin
/// carpeta `.RDC` es su propio grupo (no se agrupa por prefijo —
/// mejor no agrupar que agrupar mal).
struct RedAdapter;

impl ClipAdapter for RedAdapter {
    fn detect(&self, files: &[PathBuf]) -> bool {
        files.iter().any(|p| ext_lower(p) == ".r3d")
    }

    fn clips(&self, files: &[PathBuf]) -> Vec<ClipGroup> {
        use std::collections::BTreeMap;
        // clave: carpeta .RDC (o el propio archivo si esta suelto)
        let mut by_clip: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for p in files.iter().filter(|p| ext_lower(p) == ".r3d") {
            let rdc_parent = p
                .parent()
                .filter(|dir| {
                    dir.file_name()
                        .map(|n| n.to_string_lossy().to_uppercase().ends_with(".RDC"))
                        .unwrap_or(false)
                })
                .map(Path::to_path_buf);
            by_clip
                .entry(rdc_parent.unwrap_or_else(|| p.clone()))
                .or_default()
                .push(p.clone());
        }
        by_clip
            .into_iter()
            .map(|(key, mut essence)| {
                essence.sort();
                let id = if key.is_dir() {
                    stem_of(&key)
                } else {
                    stem_of(&essence[0])
                };
                // RMD junto al essence, dentro de la misma carpeta del clip.
                let sidecars: Vec<PathBuf> = files
                    .iter()
                    .filter(|p| ext_lower(p) == ".rmd" && p.parent() == essence[0].parent())
                    .cloned()
                    .collect();
                ClipGroup {
                    id,
                    essence,
                    sidecars,
                    missing_sidecars: Vec::new(),
                }
            })
            .collect()
    }
}

/// BRAW: autocontenido; `.sidecar` (ajuste RAW de Resolve) opcional siempre.
struct BrawAdapter;

impl ClipAdapter for BrawAdapter {
    fn detect(&self, files: &[PathBuf]) -> bool {
        files.iter().any(|p| ext_lower(p) == ".braw")
    }

    fn clips(&self, files: &[PathBuf]) -> Vec<ClipGroup> {
        files
            .iter()
            .filter(|p| ext_lower(p) == ".braw")
            .map(|p| {
                let stem = stem_of(p);
                let sidecars: Vec<PathBuf> = [
                    p.with_file_name(format!("{stem}.sidecar")),
                    p.with_file_name(format!("{stem}.braw.sidecar")),
                ]
                .into_iter()
                .filter(|c| c.exists())
                .collect();
                ClipGroup {
                    id: stem,
                    essence: vec![p.clone()],
                    sidecars,
                    missing_sidecars: Vec::new(),
                }
            })
            .collect()
    }
}

/// Canon Cinema RAW Light: CRM + XML de clip por stem.
struct CanonAdapter;

impl ClipAdapter for CanonAdapter {
    fn detect(&self, files: &[PathBuf]) -> bool {
        files.iter().any(|p| ext_lower(p) == ".crm")
    }

    fn clips(&self, files: &[PathBuf]) -> Vec<ClipGroup> {
        stem_xml_groups(files, &[".crm"])
    }

    fn sidecar_expected_by_roll_convention(&self) -> bool {
        true
    }
}

/// ARRI: MXF/ARI + XML por stem. Va ULTIMO en el orden de deteccion porque
/// `.mxf` a secas es la firma mas generica (Sony MXF ya cayo antes por M01).
struct ArriAdapter;

impl ClipAdapter for ArriAdapter {
    fn detect(&self, files: &[PathBuf]) -> bool {
        files
            .iter()
            .any(|p| matches!(ext_lower(p).as_str(), ".mxf" | ".ari"))
    }

    fn clips(&self, files: &[PathBuf]) -> Vec<ClipGroup> {
        stem_xml_groups(files, &[".mxf", ".ari"])
    }

    fn sidecar_expected_by_roll_convention(&self) -> bool {
        true
    }
}

/// Enumeracion con las MISMAS reglas que `probe::media_files`: ocultos y aux
/// dirs de Sony fuera (Sub = sub-proxies de camara, no clips).
fn candidate_files(dir: &Path) -> Vec<PathBuf> {
    collect_files(dir, true, &SONY_AUX_DIRS)
        .into_iter()
        .map(|(abs, _)| abs)
        .collect()
}

/// Punto de agrupacion UNICO. Prueba los adapters en
/// orden de firma mas especifica a mas generica y usa el primero que detecte;
/// la media que el adapter elegido no reclama cae al fallback plano (un grupo
/// de 1 archivo, completo por definicion — el fallback nunca marca
/// incompleto). Los archivos no-media que ningun grupo reclamo como sidecar
/// no son grupos.
pub fn group_clips(dir: &Path) -> Vec<ClipGroup> {
    let files = candidate_files(dir);
    let adapters: [&dyn ClipAdapter; 5] = [
        &SonyAdapter,
        &RedAdapter,
        &BrawAdapter,
        &CanonAdapter,
        &ArriAdapter,
    ];
    let mut groups: Vec<ClipGroup> = Vec::new();
    let mut claimed: BTreeSet<PathBuf> = BTreeSet::new();
    for adapter in adapters {
        if !adapter.detect(&files) {
            continue;
        }
        let mut vendor_groups = adapter.clips(&files);
        if adapter.sidecar_expected_by_roll_convention()
            && vendor_groups.iter().any(|g| !g.sidecars.is_empty())
        {
            for group in vendor_groups.iter_mut().filter(|g| g.sidecars.is_empty()) {
                group.missing_sidecars = group
                    .essence
                    .first()
                    .map(|p| vec![format!("{}.XML", stem_of(p))])
                    .unwrap_or_default();
            }
        }
        for group in &vendor_groups {
            claimed.extend(group.essence.iter().cloned());
            claimed.extend(group.sidecars.iter().cloned());
        }
        groups.extend(vendor_groups);
        break;
    }
    // Fallback plano para la media sin adapter (o sobrante del vendor). SI
    // empareja el XML de clip cuando existe (hoy `report.rs::sidecar_xml` lo
    // encuentra para cualquier media probeada, con o sin vendor reconocido),
    // pero nunca lo exige: el fallback jamas marca incompleto.
    for path in &files {
        if claimed.contains(path) {
            continue;
        }
        let ext = ext_lower(path);
        if crate::common::CAMERA_MEDIA_EXTENSIONS.contains(&ext.as_str()) {
            groups.push(ClipGroup {
                id: stem_of(path),
                essence: vec![path.clone()],
                sidecars: xml_sidecar(path).into_iter().collect(),
                missing_sidecars: Vec::new(),
            });
        }
    }
    groups.sort_by(|a, b| a.essence.first().cmp(&b.essence.first()));
    groups
}

/// Avisos "clip incompleto" del roll, uno por clip con sidecars esperados
/// ausentes. AVISO informativo: no cuenta como MISSING ni toca el gate.
pub fn completeness_warnings(dir: &Path) -> Vec<String> {
    group_clips(dir)
        .iter()
        .filter(|g| !g.missing_sidecars.is_empty())
        .map(|g| {
            crate::strings::trf(
                "engine.clip_incomplete",
                &[("id", &g.id), ("missing", &g.missing_sidecars.join(", "))],
            )
        })
        .collect()
}
