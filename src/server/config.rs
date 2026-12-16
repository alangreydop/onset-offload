//! App configuration and presets.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

pub const DEFAULT_PRESET_ID: &str = "main-unit";

const PRESETS_JSON: &str = r#"[
  {
    "id": "main-unit",
    "name": "A-cam",
    "description": "EP101, Day01, unidad MU, contador 001, carpetas preservadas y proxies editoriales.",
    "tags": ["netflix-fi", "ep101", "day01", "mu", "dual-destination", "ocf-sealed", "asc-mhl", "resolve-metadata", "proxies-editorial", "release-gate", "counter-001", "preserve-folders", "no-rename"],
    "values": {"episode_block": "EP101", "day": "Day01", "unit": "MU", "media_kind": "camera", "camera": "B_CAM", "copy_plan_b": true, "asc_mhl": true, "make_proxies": true, "pdf": true, "force": true, "proxy_profile": "editorial", "roll": "auto"}
  },
  {
    "id": "drone",
    "name": "Drone",
    "description": "EP101, Day01, unidad MU (dron en unidad principal por defecto), contador 001, carpetas preservadas y proxies de revisión.",
    "tags": ["ep101", "day01", "mu", "drone", "dual-destination", "ocf-sealed", "asc-mhl", "resolve-metadata", "proxies-review", "release-gate", "counter-001", "preserve-folders", "no-rename"],
    "values": {"episode_block": "EP101", "day": "Day01", "unit": "MU", "media_kind": "camera", "camera": "DRONE", "copy_plan_b": true, "asc_mhl": true, "make_proxies": true, "pdf": true, "force": true, "proxy_profile": "review", "roll": "auto"}
  },
  {
    "id": "small-camera",
    "name": "B-cam",
    "description": "EP101, Day01, B-cam de la unidad principal (unit MU), doble destino, reporte, metadata Resolve y proxies de revisión.",
    "tags": ["ep101", "day01", "mu", "bcam", "report", "resolve-metadata", "proxies-review", "release-gate", "counter-001", "preserve-folders", "no-rename"],
    "values": {"episode_block": "EP101", "day": "Day01", "unit": "MU", "media_kind": "camera", "camera": "C_CAM", "copy_plan_b": true, "asc_mhl": true, "make_proxies": true, "pdf": true, "force": true, "proxy_profile": "review", "roll": "auto"}
  },
  {
    "id": "sound",
    "name": "Sound",
    "description": "EP101, Day01, roll S001, doble destino, ASC MHL y registro de sonido sin proxies.",
    "tags": ["ep101", "day01", "sound", "sound-devices", "dual-destination", "opa-sealed", "asc-mhl", "release-gate", "counter-s001", "preserve-folders", "no-rename"],
    "values": {"episode_block": "EP101", "day": "Day01", "unit": "MU", "media_kind": "sound", "camera": "SOUND", "copy_plan_b": true, "asc_mhl": true, "make_proxies": false, "pdf": false, "force": true, "proxy_profile": "review", "roll": "auto"}
  },
  {
    "id": "studio-qc",
    "name": "Base",
    "description": "EP101, Day01, unidad MU, doble destino, ASC MHL, reporte, metadata Resolve y proxies editoriales.",
    "tags": ["ep101", "day01", "mu", "dual-destination", "ocf-sealed", "asc-mhl", "resolve-metadata", "proxies-editorial", "release-gate"],
    "values": {"episode_block": "EP101", "day": "Day01", "unit": "MU", "media_kind": "camera", "camera": "B_CAM", "copy_plan_b": true, "asc_mhl": true, "make_proxies": true, "pdf": true, "force": true, "proxy_profile": "editorial", "roll": "auto"}
  }
]"#;

/// escritura atomica temp+rename en
/// el MISMO directorio (mismo filesystem, rename atomico en POSIX). Un corte
/// de luz a mitad de un `fs::write` in-place trunca el JSON y el operador
/// pierde su config del dia; con esto queda o la version vieja o la nueva,
/// nunca una a medias. Crea los padres si faltan.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp-write");
    let result = (|| {
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        // Bytes en disco ANTES del rename: sin esto, un corte justo despues
        // del rename puede dejar el nombre nuevo apuntando a datos no
        // persistidos.
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// External preset catalog path, if the operator set one (`ONSET_PRESETS`).
pub fn presets_path() -> Option<PathBuf> {
    std::env::var_os("ONSET_PRESETS").map(PathBuf::from)
}

/// Read + validate an external catalog: a non-empty JSON array, else None.
fn read_external_presets(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.as_array().filter(|arr| !arr.is_empty())?;
    Some(value)
}

/// The active preset catalog: the external one at `external` when it is a
/// non-empty valid array, otherwise the built-in seed catalog. Pure (no env)
/// so it is deterministic in tests; `presets()` is the only env reader.
pub fn presets_from(external: Option<&Path>) -> Value {
    external
        .and_then(read_external_presets)
        .unwrap_or_else(|| serde_json::from_str(PRESETS_JSON).expect("built-in presets must parse"))
}

/// Active catalog as JSON for the UI: the built-in literal verbatim when there is
/// no external catalog (preserves the exact payload), the serialized external
/// catalog otherwise.
pub fn presets_json() -> String {
    match presets_path().as_deref().and_then(read_external_presets) {
        Some(value) => serde_json::to_string(&value).unwrap_or_else(|_| PRESETS_JSON.to_string()),
        None => PRESETS_JSON.to_string(),
    }
}

/// User-saved presets: a JSON array at `<data dir>/presets.json`,
/// APPENDED after the built-ins. The `ONSET_PRESETS` env catalog (16.E) stays a
/// TOTAL replacement for white-label builds and, while active, user presets are
/// ignored — the two mechanisms never mix.
pub fn user_presets_path() -> PathBuf {
    app_support_dir().join("presets.json")
}

/// Read + validate the user catalog: a JSON array of objects with string `id`
/// and `name`. Missing/garbage → empty (a broken file never breaks the app).
pub fn user_presets_from(path: Option<&Path>) -> Vec<Value> {
    let Some(path) = path else {
        return Vec::new();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.as_array().cloned())
        .map(|arr| {
            arr.into_iter()
                .filter(|p| p["id"].is_string() && p["name"].is_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The active catalog, pure over both paths: env full-override wins whole;
/// otherwise built-ins + user presets (id collisions keep the built-in).
pub fn merged_presets_from(external: Option<&Path>, user: Option<&Path>) -> Value {
    if let Some(catalog) = external.and_then(read_external_presets) {
        return catalog;
    }
    let mut all: Vec<Value> = serde_json::from_str::<Value>(PRESETS_JSON)
        .expect("built-in presets must parse")
        .as_array()
        .cloned()
        .unwrap_or_default();
    for preset in user_presets_from(user) {
        let id = preset["id"].as_str().unwrap_or("");
        if !all.iter().any(|p| p["id"].as_str() == Some(id)) {
            all.push(preset);
        }
    }
    Value::Array(all)
}

/// Find a preset in an explicit catalog (pure twin of `preset_by_id`).
pub fn preset_by_id_in(catalog: &Value, preset_id: Option<&str>) -> Value {
    let requested = preset_id.unwrap_or(DEFAULT_PRESET_ID);
    catalog
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|p| p["id"].as_str() == Some(requested))
                .cloned()
        })
        .unwrap_or_else(|| catalog[0].clone())
}

/// Config keys a preset captures (same set the built-ins carry, plus the
/// disk-order pin and the source re-read).
const PRESET_VALUE_KEYS: [&str; 14] = [
    "episode_block",
    "day",
    "unit",
    "media_kind",
    "camera",
    "copy_plan_b",
    "asc_mhl",
    "make_proxies",
    "pdf",
    "force",
    "proxy_profile",
    "roll",
    "keep_root_order",
    "verify_source",
];

/// Persist the current config as a named user preset ("Guardar como preset…").
/// The id is `user-<slug>` so it can never collide with a built-in; re-saving
/// the same name updates in place.
pub fn save_user_preset_at(path: &Path, name: &str, config: &Value) -> Result<Value, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("El preset necesita un nombre".to_string());
    }
    let id = format!("user-{}", crate::common::slugify(name));
    let mut values = serde_json::Map::new();
    for key in PRESET_VALUE_KEYS {
        if let Some(value) = config.get(key) {
            values.insert(key.to_string(), value.clone());
        }
    }
    let preset = json!({
        "id": id,
        "name": name,
        "tags": ["user"],
        "values": Value::Object(values),
    });
    let mut list = user_presets_from(Some(path));
    list.retain(|p| p["id"].as_str() != Some(id.as_str()));
    list.push(preset.clone());
    let body = serde_json::to_string_pretty(&Value::Array(list)).map_err(|e| e.to_string())?;
    atomic_write(path, body.as_bytes()).map_err(|e| e.to_string())?;
    Ok(preset)
}

pub fn save_user_preset(name: &str, config: &Value) -> Result<Value, String> {
    save_user_preset_at(&user_presets_path(), name, config)
}

pub fn presets() -> Value {
    merged_presets_from(presets_path().as_deref(), Some(&user_presets_path()))
}

pub fn preset_by_id(preset_id: Option<&str>) -> Value {
    let presets = presets();
    let requested = preset_id.unwrap_or(DEFAULT_PRESET_ID);
    presets
        .as_array()
        .and_then(|arr| {
            arr.iter()
                .find(|p| p["id"].as_str() == Some(requested))
                .cloned()
        })
        .unwrap_or_else(|| presets[0].clone())
}

pub fn apply_preset(config: Value, preset_id: Option<&str>) -> Value {
    let preset = preset_by_id(preset_id.or_else(|| config.get("preset").and_then(|p| p.as_str())));
    let mut merged = config;
    if let Some(values) = preset.get("values").and_then(|v| v.as_object()) {
        for (key, value) in values {
            merged[key] = value.clone();
        }
    }
    merged["preset"] = preset["id"].clone();
    let tags = preset
        .get("tags")
        .and_then(|t| t.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    merged["tags"] = json!(tags);
    merged
}

pub fn default_config() -> Value {
    apply_preset(
        json!({
            "source": "",
            "root": "",
            "root2": "",
            "date": chrono::Local::now().format("%Y-%m-%d").to_string(),
            "episode_block": "EP101",
            "day": "Day01",
            "unit": "MU",
            "media_kind": "camera",
            "camera": "B_CAM",
            "roll": "auto",
            "copy_plan_b": true,
            "asc_mhl": true,
            "make_proxies": true,
            "pdf": true,
            "force": true,
            "keep_root_order": false,
            // off by default — a full second read of the card
            // costs real time; the operator opts in per jornada/preset.
            "verify_source": false,
            "proxy_profile": "editorial",
            "preset": DEFAULT_PRESET_ID,
            "tags": "",
            "operator": "",
            "notes": "",
            // notify-on-settle integration. Off/empty by default —
            // zero behavior change until the operator opts in.
            "notify_webhook": "",
            "notify_cmd": "",
            "notify_on": false,
        }),
        Some(DEFAULT_PRESET_ID),
    )
}

pub fn app_support_dir() -> PathBuf {
    // Single source of truth for the per-user data dir (neutral, configurable,
    // with a legacy-brand fallback so existing installs are never orphaned).
    crate::branding::data_dir()
}

pub fn config_path() -> PathBuf {
    std::env::var_os("ONSET_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| app_support_dir().join("config.json"))
}

pub fn load_config() -> Value {
    let mut config = default_config();
    let Ok(text) = std::fs::read_to_string(config_path()) else {
        return config;
    };
    let Ok(saved) = serde_json::from_str::<Value>(&text) else {
        return config;
    };
    if let Some(saved) = saved.as_object() {
        for (key, value) in saved {
            config[key] = value.clone();
        }
    }
    // Do NOT re-apply a preset here. An unrecognized preset id (a custom/edited
    // preset, or a built-in removed in an update) must not clobber the operator's
    // saved field values with the default preset (roadmap Bug 14.3). The merged
    // values are what they saved; the unknown `preset` label is kept as-is.
    // `apply_preset` still falls back to default on an EXPLICIT unknown request.
    config
}

pub fn save_config(config: &Value) -> std::io::Result<()> {
    let config = crate::server::paths::normalize_route_config(config);
    let path = config_path();
    atomic_write(
        &path,
        serde_json::to_string_pretty(&config)
            .unwrap_or_default()
            .as_bytes(),
    )
}
