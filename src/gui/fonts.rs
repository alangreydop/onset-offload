//! Apple typography for the Consola surface (HIG: San Francisco for UI,
//! New York for reading content). Loaded from the USER'S SYSTEM at runtime
//! — Apple's developer-font license forbids redistribution, so nothing is
//! ever embedded in the binary or the bundle. Candidate order per slot:
//! the static developer-pack faces in /Library/Fonts (and ~/Library/Fonts)
//! first, then the variable system fonts every modern macOS ships
//! (/System/Library/Fonts/SFNS.ttf etc.), then egui's builtin fonts as the
//! cross-platform fallback (Windows/Linux, or a load failure). The UI runs
//! at 11–15px, all below the HIG's 20pt optical-size threshold, so the
//! Text faces are the right cut (never Display). SF Symbols stay unmapped:
//! their private-use codepoints aren't stable across releases, and older
//! macOS system fonts may lack them — the Unicode glyphs the anti-tofu
//! test guards keep working everywhere.

use std::path::{Path, PathBuf};

use super::*;

/// Which egui family a discovered font file feeds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SlotFamily {
    Proportional,
    Monospace,
    /// Registered as `FontFamily::Name(<egui_name>)` for reading surfaces
    /// (New York). Nothing in the console uses it yet — HIG reserves the
    /// serif for content, not instruments — but it's loaded and glyph-safe
    /// for future report/onboarding views.
    Named,
}

pub(crate) struct FontSlot {
    pub(crate) egui_name: &'static str,
    pub(crate) family: SlotFamily,
    pub(crate) candidates: Vec<PathBuf>,
}

/// The Apple font slots, best candidate first. Empty off macOS: the other
/// platforms ship egui's builtin fonts unchanged.
pub(crate) fn apple_font_slots() -> Vec<FontSlot> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let user_fonts = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Fonts"));
    let spread = |file: &str, system: &str| -> Vec<PathBuf> {
        let mut v = vec![PathBuf::from("/Library/Fonts").join(file)];
        if let Some(dir) = &user_fonts {
            v.push(dir.join(file));
        }
        v.push(PathBuf::from(system));
        v
    };
    vec![
        FontSlot {
            egui_name: "SF Pro Text",
            family: SlotFamily::Proportional,
            candidates: spread("SF-Pro-Text-Regular.otf", "/System/Library/Fonts/SFNS.ttf"),
        },
        FontSlot {
            egui_name: "SF Mono",
            family: SlotFamily::Monospace,
            candidates: spread("SF-Mono-Regular.otf", "/System/Library/Fonts/SFNSMono.ttf"),
        },
        FontSlot {
            egui_name: "New York",
            family: SlotFamily::Named,
            candidates: spread(
                "NewYorkMedium-Regular.otf",
                "/System/Library/Fonts/NewYork.ttf",
            ),
        },
    ]
}

/// First candidate the injected predicate accepts — pure, so the discovery
/// order is testable without touching the real filesystem.
pub(crate) fn first_existing<F>(candidates: &[PathBuf], exists: F) -> Option<PathBuf>
where
    F: Fn(&Path) -> bool,
{
    candidates.iter().find(|p| exists(p)).cloned()
}

/// A non-Regular weight of SF Pro Text, registered as its own named egui
/// family (Regular/400 stays `FontFamily::Proportional`, already handled by
/// `apple_font_slots()`). Design v2 (guideline 07) specifies real weights —
/// 500/600/700 — as part of the type hierarchy, not decoration, so callers
/// pick a family explicitly instead of relying on `.strong()` (which only
/// changes text COLOR in egui, never the font face).
pub(crate) struct WeightFace {
    /// egui family name; also the constant callers select via `family_*()`.
    pub(crate) egui_name: &'static str,
    /// Static developer-pack face for this exact weight (loaded as-is, no
    /// variation tweak needed — it's already cut at the right weight).
    dev_pack_file: &'static str,
    /// `wght` value requested from the system's variable San Francisco
    /// (`/System/Library/Fonts/SFNS.ttf`, confirmed via `fonttools` to carry
    /// a `wght` axis 1..1000, default 400) when no static face is
    /// available — the path every non-developer machine takes.
    wght: f32,
}

pub(crate) const WEIGHT_FACES: [WeightFace; 3] = [
    WeightFace {
        egui_name: "SF Pro Text Medium",
        dev_pack_file: "SF-Pro-Text-Medium.otf",
        wght: 500.0,
    },
    WeightFace {
        egui_name: "SF Pro Text Semibold",
        dev_pack_file: "SF-Pro-Text-Semibold.otf",
        wght: 600.0,
    },
    WeightFace {
        egui_name: "SF Pro Text Bold",
        dev_pack_file: "SF-Pro-Text-Bold.otf",
        wght: 700.0,
    },
];

pub(crate) fn family_medium() -> egui::FontFamily {
    egui::FontFamily::Name(WEIGHT_FACES[0].egui_name.into())
}
pub(crate) fn family_semibold() -> egui::FontFamily {
    egui::FontFamily::Name(WEIGHT_FACES[1].egui_name.into())
}
pub(crate) fn family_bold() -> egui::FontFamily {
    egui::FontFamily::Name(WEIGHT_FACES[2].egui_name.into())
}

const SYSTEM_SF_VARIABLE: &str = "/System/Library/Fonts/SFNS.ttf";

/// Candidate developer-pack paths for a weight face (mirrors
/// `apple_font_slots`'s `spread` — `/Library/Fonts` then `~/Library/Fonts`).
fn dev_pack_candidates(file: &str) -> Vec<PathBuf> {
    let mut v = vec![PathBuf::from("/Library/Fonts").join(file)];
    if let Some(home) = std::env::var_os("HOME") {
        v.push(PathBuf::from(home).join("Library/Fonts").join(file));
    }
    v
}

/// egui font definitions with whatever Apple faces this machine has
/// PREPENDED to the builtin families (never replacing them: the builtins
/// are the glyph-coverage safety net the anti-tofu test relies on).
pub(crate) fn definitions() -> egui::FontDefinitions {
    let mut defs = egui::FontDefinitions::default();
    for slot in apple_font_slots() {
        let Some(path) = first_existing(&slot.candidates, |p| p.is_file()) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        defs.font_data.insert(
            slot.egui_name.to_owned(),
            std::sync::Arc::new(egui::FontData::from_owned(bytes)),
        );
        match slot.family {
            SlotFamily::Proportional => {
                defs.families
                    .entry(egui::FontFamily::Proportional)
                    .or_default()
                    .insert(0, slot.egui_name.to_owned());
            }
            SlotFamily::Monospace => {
                defs.families
                    .entry(egui::FontFamily::Monospace)
                    .or_default()
                    .insert(0, slot.egui_name.to_owned());
            }
            SlotFamily::Named => {
                let mut chain = vec![slot.egui_name.to_owned()];
                chain.extend(
                    defs.families
                        .get(&egui::FontFamily::Proportional)
                        .cloned()
                        .unwrap_or_default(),
                );
                defs.families
                    .insert(egui::FontFamily::Name(slot.egui_name.into()), chain);
            }
        }
    }

    // Weight faces. cfg-gated like apple_font_slots: off macOS there is
    // nothing Apple-specific to try, so every name below falls straight
    // to the `or_insert_with` default chain (builtins only) — same visual
    // result as before this feature existed, never a missing-family panic.
    let fallback_chain: Vec<String> = defs
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for face in &WEIGHT_FACES {
        let mut chain = Vec::new();
        if cfg!(target_os = "macos") {
            let dev_candidates = dev_pack_candidates(face.dev_pack_file);
            if let Some(path) = first_existing(&dev_candidates, |p| p.is_file()) {
                if let Ok(bytes) = std::fs::read(&path) {
                    defs.font_data.insert(
                        face.egui_name.to_owned(),
                        std::sync::Arc::new(egui::FontData::from_owned(bytes)),
                    );
                    chain.push(face.egui_name.to_owned());
                }
            } else if let Ok(bytes) = std::fs::read(SYSTEM_SF_VARIABLE) {
                // Same variable-font bytes as the Proportional slot, but
                // registered under THIS weight's own name with a `wght`
                // coordinate tweak — ab_glyph/epaint resolve the instance
                // at rasterization time, no separate file needed.
                let tweak = egui::FontTweak {
                    coords: egui::epaint::text::VariationCoords::new([(*b"wght", face.wght)]),
                    ..Default::default()
                };
                defs.font_data.insert(
                    face.egui_name.to_owned(),
                    std::sync::Arc::new(egui::FontData::from_owned(bytes).tweak(tweak)),
                );
                chain.push(face.egui_name.to_owned());
            }
        }
        chain.extend(fallback_chain.clone());
        defs.families
            .insert(egui::FontFamily::Name(face.egui_name.into()), chain);
    }

    defs
}

/// Install the Apple typography, validating it first: a font file ab_glyph
/// can't parse would panic at the app's FIRST layout, and "the app won't
/// launch" is the worst possible failure mode for a set tool (guarantee #3:
/// never block the day). A definition set that fails the probe is dropped
/// wholesale in favor of egui's builtin fonts.
pub(crate) fn install_fonts(ctx: &egui::Context) {
    let defs = definitions();
    let probe = egui::Context::default();
    probe.set_fonts(defs.clone());
    let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = probe.run_ui(egui::RawInput::default(), |ui| {
            let _ = ui
                .ctx()
                .fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(13.0), 'A'));
        });
    }))
    .is_ok();
    if ok {
        ctx.set_fonts(defs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_existing_respects_candidate_order() {
        let candidates = vec![
            PathBuf::from("/dev-pack/SF-Pro-Text-Regular.otf"),
            PathBuf::from("/user/SF-Pro-Text-Regular.otf"),
            PathBuf::from("/system/SFNS.ttf"),
        ];
        // Developer static face wins over the system variable font.
        let picked = first_existing(&candidates, |p| !p.starts_with("/user"));
        assert_eq!(
            picked,
            Some(PathBuf::from("/dev-pack/SF-Pro-Text-Regular.otf"))
        );
        // Clean end-user machine: only the system font exists.
        let picked = first_existing(&candidates, |p| p.starts_with("/system"));
        assert_eq!(picked, Some(PathBuf::from("/system/SFNS.ttf")));
        // Nothing found: caller keeps egui's builtin fonts.
        assert_eq!(first_existing(&candidates, |_| false), None);
    }

    #[test]
    fn slots_cover_ui_mono_and_reading_with_system_fallbacks() {
        if !cfg!(target_os = "macos") {
            assert!(apple_font_slots().is_empty());
            return;
        }
        let slots = apple_font_slots();
        assert_eq!(slots.len(), 3);
        for (slot, family, system_tail) in [
            (&slots[0], SlotFamily::Proportional, "SFNS.ttf"),
            (&slots[1], SlotFamily::Monospace, "SFNSMono.ttf"),
            (&slots[2], SlotFamily::Named, "NewYork.ttf"),
        ] {
            assert_eq!(slot.family, family, "{}", slot.egui_name);
            let last = slot.candidates.last().expect("candidates");
            assert!(
                last.starts_with("/System/Library/Fonts") && last.ends_with(system_tail),
                "{}: last candidate must be the system font, got {}",
                slot.egui_name,
                last.display()
            );
        }
    }

    /// On macOS every machine has at least the system SF fonts, so the
    /// definitions must lead with SF in both base families — this is the
    /// closest headless approximation of "the app renders in SF".
    #[test]
    fn definitions_lead_with_sf_on_macos() {
        if !cfg!(target_os = "macos") {
            return;
        }
        let defs = definitions();
        assert_eq!(
            defs.families[&egui::FontFamily::Proportional][0],
            "SF Pro Text",
            "UI text must render in San Francisco"
        );
        assert_eq!(
            defs.families[&egui::FontFamily::Monospace][0],
            "SF Mono",
            "the engine log must render in SF Mono"
        );
        assert!(
            defs.families
                .contains_key(&egui::FontFamily::Name("New York".into())),
            "New York must be registered for reading surfaces"
        );
    }

    /// Design v2 (guideline 07): weight is part of the type hierarchy, not
    /// decoration (`.strong()` only recolors text in egui, it never changes
    /// the face). `family_medium/semibold/bold()` must always resolve to a
    /// REGISTERED family — referencing an unregistered `FontFamily::Name`
    /// panics inside epaint ("is not bound to any fonts"), which would be
    /// exactly the "app won't launch" failure guarantee #3 forbids. This
    /// must hold even with zero SF fonts found (non-macOS, or a load
    /// failure) — the whole reason `fallback_chain` is unconditional.
    #[test]
    fn weight_families_are_always_registered_never_panic_on_missing_family() {
        let defs = definitions();
        for family in [family_medium(), family_semibold(), family_bold()] {
            let chain = defs.families.get(&family).unwrap_or_else(|| {
                panic!("{family:?} must be registered — referencing it would panic")
            });
            assert!(!chain.is_empty(), "{family:?} must resolve to >=1 font");
        }
    }

    /// On this session's dev machine (developer font pack installed), each
    /// weight must load the developer pack's OWN static face for that exact
    /// weight — not a shared/tweaked file — because a static face needs no
    /// variation coordinate. Confirms the dev-pack branch actually fires
    /// and doesn't fall through to the SFNS.ttf tweak path when it need not.
    #[test]
    fn weight_faces_prefer_the_dev_pack_static_file_when_present() {
        if !cfg!(target_os = "macos") {
            return;
        }
        for face in &WEIGHT_FACES {
            let dev_path = PathBuf::from("/Library/Fonts").join(face.dev_pack_file);
            if !dev_path.is_file() {
                continue; // this machine lacks the dev pack — nothing to assert
            }
            let defs = definitions();
            let registered = defs
                .font_data
                .get(face.egui_name)
                .unwrap_or_else(|| panic!("{} must be registered", face.egui_name));
            let on_disk = std::fs::read(&dev_path).expect("dev pack file must read");
            assert_eq!(
                registered.font.as_ref(),
                on_disk.as_slice(),
                "{} must load the dev-pack static face verbatim, not a tweaked variable font",
                face.egui_name
            );
        }
    }
}
