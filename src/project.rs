use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Per-project identity. `Default` is a brand-neutral seed (the DIT renames it to
/// their show); the camera roster and slug are taken from the live `offload`
/// constants so the seed cannot drift from them while consumers are migrated.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub name: String,
    pub slug: String,
    pub cameras: Vec<String>,
    pub layout: LayoutSpec,
    pub ascmhl_author: String,
    pub qc: QcSpec,
    pub roll: RollGrammar,
    pub color: ColorSpec,
    /// Dailies look + proxy ladder. Default reproduces today's
    /// editorial/review pair exactly (`dailies_spec_default_preserves_current_behavior`).
    pub dailies: DailiesSpec,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            name: "Proyecto".to_string(),
            slug: crate::offload::PROJECT_SLUG.to_string(),
            cameras: crate::offload::VALID_CAMERAS
                .iter()
                .map(|c| c.to_string())
                .collect(),
            layout: LayoutSpec::default(),
            ascmhl_author: "DIT".to_string(),
            qc: QcSpec::default(),
            roll: RollGrammar::default(),
            color: ColorSpec::default(),
            dailies: DailiesSpec::default(),
        }
    }
}

/// Dailies look (LUT + burn-ins) and the proxy codec ladder. `lut`
/// is a `.cube` 3D LUT path; `None` means no look applied (today's behavior).
/// Burn-ins default off. The default ladder is exactly today's editorial
/// (ProRes proxy) + review (H.264) pair — see `proxy::ffmpeg_argv`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DailiesSpec {
    pub lut: Option<String>,
    pub burn_timecode: bool,
    pub burn_clipname: bool,
    pub ladder: Vec<ProxyRung>,
}

impl Default for DailiesSpec {
    fn default() -> Self {
        Self {
            lut: None,
            burn_timecode: false,
            burn_clipname: false,
            ladder: vec![
                ProxyRung {
                    id: "editorial".to_string(),
                    codec: "prores_proxy".to_string(),
                    scale: Some("1920:-2".to_string()),
                    container: "mov".to_string(),
                },
                ProxyRung {
                    id: "review".to_string(),
                    codec: "h264".to_string(),
                    scale: Some("1920:-2".to_string()),
                    container: "mp4".to_string(),
                },
            ],
        }
    }
}

/// One rung of the proxy ladder. `codec` is a key into `proxy::ffmpeg_argv`'s
/// fixed codec presets (`prores_proxy|prores_lt|prores_hq|dnxhr|h264|h265`),
/// not a raw ffmpeg codec name — this keeps a rung's on-disk/JSON shape
/// stable even if a preset's exact flags change later.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyRung {
    pub id: String,
    pub codec: String,
    pub scale: Option<String>,
    pub container: String,
}

impl Default for ProxyRung {
    fn default() -> Self {
        Self {
            id: String::new(),
            codec: String::new(),
            scale: None,
            container: "mov".to_string(),
        }
    }
}

/// Camera/sound roll naming. Camera rolls are `{camera}{camera_infix}{NNN}` (e.g.
/// `B_CAM_A001`), sound rolls are `{sound_prefix}{NNN}` (e.g. `S001`), with the
/// reel number zero-padded to `digits`. Defaults reproduce the seed roll grammar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RollGrammar {
    pub camera_infix: String,
    pub sound_prefix: String,
    pub digits: usize,
}

impl Default for RollGrammar {
    fn default() -> Self {
        RollGrammar {
            camera_infix: "_A".to_string(),
            sound_prefix: "S".to_string(),
            digits: 3,
        }
    }
}

/// Folder layout (Netflix-FI by default). Strings, not paths, so a project can
/// rename the top-level dirs and the media subdirs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutSpec {
    pub production_dir: String,
    pub dailies_dir: String,
    pub reports_dir: String,
    pub camera_media_dir: String,
    pub sound_media_dir: String,
}

impl Default for LayoutSpec {
    fn default() -> Self {
        LayoutSpec {
            production_dir: "01_PRODUCTION".to_string(),
            dailies_dir: "02_DAILIES".to_string(),
            reports_dir: "09_REPORTS".to_string(),
            camera_media_dir: "Camera_Media".to_string(),
            sound_media_dir: "Sound_Media".to_string(),
        }
    }
}

impl LayoutSpec {
    /// `<root>/<production_dir>/<shootday>` — the per-day production (OCF) root.
    pub fn production(&self, root: &Path, shootday: &str) -> PathBuf {
        root.join(&self.production_dir).join(shootday)
    }

    /// `<root>/<dailies_dir>/<shootday>` — the per-day dailies root.
    pub fn dailies(&self, root: &Path, shootday: &str) -> PathBuf {
        root.join(&self.dailies_dir).join(shootday)
    }

    /// `<root>/<reports_dir>/<shootday>` — the per-day reports root.
    pub fn reports(&self, root: &Path, shootday: &str) -> PathBuf {
        root.join(&self.reports_dir).join(shootday)
    }

    /// Media subdir for a media kind: `sound_media_dir` for sound, else
    /// `camera_media_dir`.
    pub fn media_subdir(&self, media_kind: &str) -> &str {
        if media_kind == "sound" {
            &self.sound_media_dir
        } else {
            &self.camera_media_dir
        }
    }
}

/// Acceptable-format QC defaults for the camera report. 0 width/height or `None`
/// fps disables that check (the generic no-assertion default from 14.2).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QcSpec {
    pub expected_width: i64,
    pub expected_height: i64,
    pub expected_fps: Option<f64>,
}

/// ACES 2.0 / CDL color pipeline configuration. Defaults are identity/empty so
/// that existing projects are never silently color-transformed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorSpec {
    pub aces_idt: String,
    pub aces_odt: String,
    pub lmt_sop: Sop,
    pub lmt_saturation: f64,
}

impl Default for ColorSpec {
    fn default() -> Self {
        Self {
            aces_idt: String::new(),
            aces_odt: String::new(),
            lmt_sop: Sop::default(),
            lmt_saturation: 1.0,
        }
    }
}

/// CDL SOP triple. Default is identity (slope=1, offset=0, power=1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sop {
    pub slope: [f64; 3],
    pub offset: [f64; 3],
    pub power: [f64; 3],
}

impl Default for Sop {
    fn default() -> Self {
        Self {
            slope: [1.0, 1.0, 1.0],
            offset: [0.0, 0.0, 0.0],
            power: [1.0, 1.0, 1.0],
        }
    }
}

impl Project {
    /// Parse a project profile from JSON; missing fields inherit the seed default.
    pub fn from_json_str(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    /// Pretty JSON for `project.json`.
    pub fn to_json_string(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Load a profile, merging the file over the seed default. Any read/parse
    /// failure returns the default so a missing or hand-broken profile never
    /// crashes the engine.
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| Self::from_json_str(&text).ok())
            .unwrap_or_default()
    }

    /// Persist the profile as JSON, creating the parent dir if needed.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_json_string())
    }
}

/// Resolve the active project profile path: `ONSET_PROJECT` if set, else
/// `project.json` in the per-user data dir.
pub fn project_path() -> PathBuf {
    std::env::var_os("ONSET_PROJECT")
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::branding::data_dir().join("project.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::offload::{PROJECT_SLUG, VALID_CAMERAS};

    #[test]
    fn default_project_is_brand_agnostic() {
        // El proyecto por defecto es neutro; el real lo escribe el operador.
        let p = Project::default();
        assert_eq!(p.name, "Proyecto");
        assert_eq!(p.slug, "proyecto");
        assert_eq!(p.ascmhl_author, "DIT");
        assert_eq!(p.layout.production_dir, "01_PRODUCTION");
        assert_eq!(p.layout.dailies_dir, "02_DAILIES");
        assert_eq!(p.layout.reports_dir, "09_REPORTS");
        assert_eq!(p.layout.camera_media_dir, "Camera_Media");
        assert_eq!(p.layout.sound_media_dir, "Sound_Media");
        assert_eq!(p.qc.expected_width, 0);
        assert_eq!(p.qc.expected_height, 0);
        assert_eq!(p.qc.expected_fps, None);
        assert_eq!(p.roll.camera_infix, "_A");
        assert_eq!(p.roll.sound_prefix, "S");
        assert_eq!(p.roll.digits, 3);
        assert_eq!(p.color.aces_idt, "");
        assert_eq!(p.color.aces_odt, "");
        assert_eq!(p.color.lmt_saturation, 1.0);
        assert_eq!(p.color.lmt_sop, Sop::default());
    }

    #[test]
    fn dailies_spec_default_has_the_current_two_rung_ladder() {
        let d = DailiesSpec::default();
        assert_eq!(d.lut, None);
        assert!(!d.burn_timecode);
        assert!(!d.burn_clipname);
        assert_eq!(d.ladder.len(), 2);
        assert_eq!(d.ladder[0].id, "editorial");
        assert_eq!(d.ladder[0].codec, "prores_proxy");
        assert_eq!(d.ladder[0].scale.as_deref(), Some("1920:-2"));
        assert_eq!(d.ladder[0].container, "mov");
        assert_eq!(d.ladder[1].id, "review");
        assert_eq!(d.ladder[1].codec, "h264");
        assert_eq!(d.ladder[1].container, "mp4");
    }

    #[test]
    fn dailies_spec_round_trips_through_json() {
        let mut p = Project::default();
        p.dailies.lut = Some("/looks/show.cube".into());
        p.dailies.burn_timecode = true;
        let json = p.to_json_string();
        let loaded = Project::from_json_str(&json).unwrap();
        assert_eq!(loaded.dailies, p.dailies);
    }

    #[test]
    fn color_spec_round_trips_through_json() {
        let mut p = Project::default();
        p.color.aces_idt = "ACEScsc.Academy.Rec2020_10bit_in_ACES2065-1".into();
        p.color.aces_odt = "ACES 2.0 Rec.709".into();
        p.color.lmt_saturation = 1.2;
        p.color.lmt_sop.slope = [1.1, 1.05, 1.0];
        let json = p.to_json_string();
        let loaded = Project::from_json_str(&json).unwrap();
        assert_eq!(loaded.color, p.color);
    }

    #[test]
    fn default_seed_matches_live_constants_no_drift() {
        // The constants stay the source of truth until consumers migrate; the seed
        // must equal them so the default Project changes nothing.
        let p = Project::default();
        assert_eq!(p.slug, PROJECT_SLUG);
        assert_eq!(p.cameras, VALID_CAMERAS.to_vec());
    }

    #[test]
    fn partial_json_overrides_only_named_fields() {
        let p = Project::from_json_str(r#"{"name":"My Film","slug":"my_film"}"#).unwrap();
        assert_eq!(p.name, "My Film");
        assert_eq!(p.slug, "my_film");
        // Unset fields inherit the seed.
        assert_eq!(p.cameras, VALID_CAMERAS.to_vec());
        assert_eq!(p.layout.camera_media_dir, "Camera_Media");
        assert_eq!(p.ascmhl_author, "DIT");
    }

    #[test]
    fn roundtrip_serialize_deserialize() {
        let p = Project::default();
        let json = p.to_json_string();
        let back = Project::from_json_str(&json).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn load_missing_or_garbage_returns_default() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(
            Project::load(&tmp.path().join("nope.json")),
            Project::default()
        );
        let garbage = tmp.path().join("bad.json");
        std::fs::write(&garbage, b"not json {{{{").unwrap();
        assert_eq!(Project::load(&garbage), Project::default());
    }
}
