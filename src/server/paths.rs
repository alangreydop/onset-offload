//! Destination paths, mounted volumes and folder pickers.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

pub const PROJECT_ROOT_FOLDER: &str = "DEMO_FILM";
pub const PROJECT_TOP_LEVEL_DIRS: [&str; 3] = ["01_PRODUCTION", "02_DAILIES", "09_REPORTS"];

/// Walk a selected destination up/down to the DEMO_FILM project root.
/// Forma nativa y CONSISTENTE de una ruta: reconstruida componente a
/// componente, para que todas las ramas de normalize_destination_path
/// devuelvan el mismo separador. PathBuf NO convierte separadores del
/// string original (solo push/join insertan el nativo), así que en Windows
/// la rama passthrough devolvía "/Volumes/x" y la rama de recorte
/// "\\Volumes\\x" — mezcla vista en el CI windows real (2026-07-08). En
/// unix es identidad.
fn native_form(path: &Path) -> String {
    let mut out = PathBuf::new();
    for component in path.components() {
        out.push(component.as_os_str());
    }
    out.to_string_lossy().to_string()
}

pub fn normalize_destination_path(path: &str) -> String {
    let value = path.trim();
    if value.is_empty() {
        return String::new();
    }
    let candidate = PathBuf::from(value);
    let parts: Vec<String> = candidate
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    let marker_index = parts
        .iter()
        .position(|part| PROJECT_TOP_LEVEL_DIRS.contains(&part.as_str()));
    if let Some(index) = marker_index {
        if index == 0 {
            return candidate.parent().map(native_form).unwrap_or_default();
        }
        let mut rebuilt = PathBuf::new();
        for part in &parts[..index] {
            rebuilt.push(part);
        }
        return native_form(&rebuilt);
    }
    if candidate
        .file_name()
        .map(|n| n != PROJECT_ROOT_FOLDER)
        .unwrap_or(true)
    {
        let project_child = candidate.join(PROJECT_ROOT_FOLDER);
        if project_child.is_dir() {
            return native_form(&project_child);
        }
    }
    native_form(&candidate)
}

pub fn normalize_route_config(data: &Value) -> Value {
    let mut normalized = data.clone();
    for key in ["root", "root2"] {
        let value = data.get(key).and_then(|v| v.as_str()).unwrap_or("");
        normalized[key] = json!(normalize_destination_path(value));
    }
    normalized
}

pub fn location_payload(path: &Path) -> Value {
    // En Windows las raíces de unidad no tienen file_name(): sin el fallback
    // de etiqueta, la tarjeta del DIT se llamaría "L:\" en vez de "LUMIX (L:)".
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .or_else(|| drive_root_display_name(path))
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let mut payload = json!({
        "name": name,
        "path": path.to_string_lossy(),
        "project_path": normalize_destination_path(&path.to_string_lossy()),
    });
    // Physical identity participates in the topology signature.  A card
    // replacement at the same mount path/label must still invalidate proof.
    // Lookup failure stays absent here (the list remains usable), while the
    // release resolver below treats the same failure as blocking.
    if let Ok((stable_id, mount_path)) = stable_volume_info(path) {
        payload["stable_id"] = json!(stable_id);
        payload["mount_path"] = json!(mount_path);
    }
    if let Some((free_bytes, total_bytes)) = filesystem_stats(path) {
        let free_gb = free_bytes as f64 / 1_073_741_824.0;
        let total_gb = total_bytes as f64 / 1_073_741_824.0;
        payload["free_bytes"] = json!(free_bytes);
        payload["total_bytes"] = json!(total_bytes);
        payload["free_gb"] = json!(free_gb);
        payload["total_gb"] = json!(total_gb);
        if total_bytes > 0 {
            let used_pct = ((total_bytes - free_bytes) as f64 / total_bytes as f64) * 100.0;
            payload["used_pct"] = json!(used_pct);
        }
    }
    payload
}

/// Platform-native filesystem identity. Never derive this from a label or
/// path: both can be reused after media is swapped.
#[cfg(unix)]
pub fn stable_volume_info(path: &Path) -> Result<(String, String), String> {
    use std::os::unix::fs::MetadataExt;

    let canonical = std::fs::canonicalize(path)
        .map_err(|err| format!("cannot resolve volume path {}: {err}", path.display()))?;
    let device = std::fs::metadata(&canonical)
        .map_err(|err| format!("cannot stat volume path {}: {err}", canonical.display()))?
        .dev();

    // Walk to the filesystem boundary so the human-readable mount path is
    // accurate even when config points at DEMO_FILM or a deeper folder.
    let mut mount = canonical.clone();
    while let Some(parent) = mount.parent() {
        let parent_device = std::fs::metadata(parent)
            .map_err(|err| format!("cannot stat volume parent {}: {err}", parent.display()))?
            .dev();
        if parent_device != device {
            break;
        }
        if parent == mount {
            break;
        }
        mount = parent.to_path_buf();
    }
    Ok((
        format!("unix-dev:{device}"),
        mount.to_string_lossy().into_owned(),
    ))
}

#[cfg(windows)]
pub fn stable_volume_info(path: &Path) -> Result<(String, String), String> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetVolumePathNameW(
            lpsz_file_name: *const u16,
            lpsz_volume_path_name: *mut u16,
            cch_buffer_length: u32,
        ) -> i32;
        fn GetVolumeInformationW(
            lp_root_path_name: *const u16,
            lp_volume_name_buffer: *mut u16,
            n_volume_name_size: u32,
            lp_volume_serial_number: *mut u32,
            lp_maximum_component_length: *mut u32,
            lp_file_system_flags: *mut u32,
            lp_file_system_name_buffer: *mut u16,
            n_file_system_name_size: u32,
        ) -> i32;
    }

    let input: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut root = [0u16; 261];
    if unsafe { GetVolumePathNameW(input.as_ptr(), root.as_mut_ptr(), root.len() as u32) } == 0 {
        return Err(format!(
            "cannot resolve Windows volume root for {}",
            path.display()
        ));
    }
    let mut serial = 0u32;
    if unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            std::ptr::null_mut(),
            0,
            &mut serial,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    } == 0
    {
        return Err(format!(
            "cannot read Windows volume serial for {}",
            path.display()
        ));
    }
    let len = root.iter().position(|&c| c == 0).unwrap_or(root.len());
    let mount_path = String::from_utf16_lossy(&root[..len]);
    if mount_path.trim().is_empty() {
        return Err(format!("empty Windows volume root for {}", path.display()));
    }
    Ok((format!("windows-volume:{serial:08X}"), mount_path))
}

#[cfg(not(any(unix, windows)))]
pub fn stable_volume_info(path: &Path) -> Result<(String, String), String> {
    Err(format!(
        "stable volume identity is unsupported for {}",
        path.display()
    ))
}

pub struct NativeVolumeIdentityResolver;

impl crate::gui_model::VolumeIdentityResolver for NativeVolumeIdentityResolver {
    fn resolve(&self, path: &Path) -> Result<crate::gui_model::VolumeIdentity, String> {
        let (stable_id, mount_path) = stable_volume_info(path)?;
        Ok(crate::gui_model::VolumeIdentity {
            stable_id,
            mount_path,
        })
    }
}

#[cfg(unix)]
fn filesystem_stats(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;

    let cstr = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(cstr.as_ptr(), &mut stat) } != 0 {
        return None;
    }
    let block_size = stat.f_frsize as u64;
    let free = stat.f_bavail as u64 * block_size;
    let total = stat.f_blocks as u64 * block_size;
    Some((free, total))
}

/// Windows: GetDiskFreeSpaceExW (disponible para el usuario + total). Antes
/// esta rama devolvía None y la GUI no tenía ni espacio libre ni el guard
/// "la tarjeta no cabe" con datos. extern directa a kernel32 — cero deps
/// nuevas (patrón workflow::dir_free_bytes).
#[cfg(windows)]
fn filesystem_stats(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;
    }
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available: u64 = 0;
    let mut total: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some((available, total))
}

#[cfg(not(any(unix, windows)))]
fn filesystem_stats(_path: &Path) -> Option<(u64, u64)> {
    None
}

/// Windows: nombre legible de una raíz de unidad, como lo ve el tester en el
/// Explorador ("LUMIX (L:)"). GetVolumeInformationW sobre la raíz; None si la
/// ruta no es una raíz o la llamada falla (el caller cae al path crudo).
#[cfg(windows)]
fn drive_root_display_name(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetVolumeInformationW(
            lp_root_path_name: *const u16,
            lp_volume_name_buffer: *mut u16,
            n_volume_name_size: u32,
            lp_volume_serial_number: *mut u32,
            lp_maximum_component_length: *mut u32,
            lp_file_system_flags: *mut u32,
            lp_file_system_name_buffer: *mut u16,
            n_file_system_name_size: u32,
        ) -> i32;
    }
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.last() != Some(&(u16::from(b'\\'))) {
        wide.push(u16::from(b'\\'));
    }
    wide.push(0);
    let mut label = [0u16; 261];
    let ok = unsafe {
        GetVolumeInformationW(
            wide.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let len = label.iter().position(|&c| c == 0).unwrap_or(0);
    let text = String::from_utf16_lossy(&label[..len]);
    let letter = path.to_string_lossy().chars().next()?;
    Some(if text.is_empty() {
        format!("{letter}:")
    } else {
        format!("{text} ({letter}:)")
    })
}

#[cfg(not(windows))]
fn drive_root_display_name(_path: &Path) -> Option<String> {
    None
}

pub fn platform_storage_paths() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let root = Path::new("/Volumes");
        let Ok(entries) = std::fs::read_dir(root) else {
            return Vec::new();
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        paths.sort_by_key(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        });
        paths
    }
    // Windows: enumerar letras montadas. Antes esta rama caía al escaneo de
    // /media|/mnt (inexistentes) y la GUI decía "Sin volúmenes montados" con
    // seis unidades conectadas (visto en uso real). Fijas y
    // extraíbles: la tarjeta (lector) y los discos del DIT; fuera CD-ROM y
    // unidades de red (latencia/semántica no aptas para offload verificado).
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetLogicalDrives() -> u32;
            fn GetDriveTypeW(lp_root_path_name: *const u16) -> u32;
        }
        const DRIVE_REMOVABLE: u32 = 2;
        const DRIVE_FIXED: u32 = 3;
        let mask = unsafe { GetLogicalDrives() };
        let mut paths: Vec<PathBuf> = Vec::new();
        for bit in 0..26u32 {
            if mask & (1u32 << bit) == 0 {
                continue;
            }
            let root = format!("{}:\\", (b'A' + bit as u8) as char);
            let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
            let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
            if kind == DRIVE_REMOVABLE || kind == DRIVE_FIXED {
                paths.push(PathBuf::from(root));
            }
        }
        paths
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        let user = std::env::var("USER").unwrap_or_default();
        for root in [PathBuf::from("/media").join(&user), PathBuf::from("/mnt")] {
            if let Ok(entries) = std::fs::read_dir(&root) {
                candidates.extend(entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            }
        }
        candidates.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        candidates
    }
}

pub fn list_storage_locations(config: &Value) -> Vec<Value> {
    let mut paths = platform_storage_paths();
    for key in ["source", "root", "root2"] {
        let value = config
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or("");
        if !value.is_empty() {
            paths.push(PathBuf::from(value));
        }
    }
    let mut seen = std::collections::HashSet::new();
    let mut locations = Vec::new();
    for path in paths {
        let key = path.to_string_lossy().to_string();
        if seen.insert(key) {
            locations.push(location_payload(&path));
        }
    }
    locations
}
