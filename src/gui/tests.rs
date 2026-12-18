//! Headless layout tests for the gui module: real egui layout at a
//! fixed width (no window), plus the systemic anti-tofu glyph check.
//! Lives as gui::tests (child module), so it sees pub(crate) items
//! and the parent's imports via `use super::*`.

use super::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Render `render` inside a headless egui frame whose panel is exactly
/// `width` wide, and return the rects the closure collected. Real egui
/// layout runs (default fonts ship with the crate), so widget geometry is
/// the same math the app uses — no window needed.
fn layout_at_width<F>(width: f32, mut render: F) -> Vec<egui::Rect>
where
    F: FnMut(&mut egui::Ui, &Rc<RefCell<Vec<egui::Rect>>>),
{
    let ctx = egui::Context::default();
    // Design v2: widgets now select real weight faces (`sf_text`, family
    // names like "SF Pro Text Semibold") instead of `.strong()`. A bare
    // `Context::default()` never registers those names, and epaint PANICS
    // on an unbound `FontFamily::Name` — install the same definitions
    // `run_app` does so this harness measures the real font stack.
    ctx.set_fonts(fonts::definitions());
    let rects: Rc<RefCell<Vec<egui::Rect>>> = Rc::new(RefCell::new(Vec::new()));
    let sink = rects.clone();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(width, 2000.0),
        )),
        ..Default::default()
    };
    // `run_ui` hands back a full-screen `Ui` directly; bounding it to
    // `width` makes the panel content width EXACTLY the wrap boundary the
    // app relies on, with no hidden frame padding.
    let _ = ctx.run_ui(input, |ui| {
        ui.set_max_width(width);
        render(ui, &sink);
    });
    rects.take()
}

/// Mirrors `project_summary_grid`'s real structure (2-column Grid, 4
/// chips) at the tight end of the Jornada column's width range — the
/// setup that turned "PROYECTO" into "PROYE/CTO" and "Mountain Road"
/// into three stacked lines. The wrapping label reported its own
/// wrapped (small) size back into the Grid's column-width negotiation,
/// which shrank the column further each pass — the same self-reinforcing
/// collapse `chip_response` had before its `Extend`/`Truncate` fix.
#[test]
fn summary_chip_stays_single_line_inside_the_summary_grid() {
    let width = 300.0;
    let rects = layout_at_width(width, |ui, sink| {
        egui::Grid::new("summary_chip_test_grid")
            .num_columns(2)
            .spacing([24.0, 8.0])
            .show(ui, |ui| {
                for (label, value) in [
                    ("PROYECTO", "Mountain Road"),
                    ("ROLLO", "B_CAM_A002"),
                    ("CÁMARA", "D_CAM"),
                    ("DIT", "Luis"),
                ] {
                    let r = ui
                        .scope(|ui| summary_chip(ui, label, value.to_string()))
                        .response
                        .rect;
                    sink.borrow_mut().push(r);
                    if label == "ROLLO" || label == "DIT" {
                        ui.end_row();
                    }
                }
            });
    });
    for rect in &rects {
        assert!(
            rect.height() <= 40.0,
            "summary chip wrapped onto extra lines: height={} at width={width}",
            rect.height()
        );
    }
}

/// The 3-column shell zeroes `item_spacing.x` (see the column layout in
/// `render_main`) and every child Ui inherits it — so the free-space
/// label/value of the plan panel rendered glued: "Libre0 GB". The gap
/// must live INSIDE `metric_pair`, immune to whatever spacing the
/// context inherited. Measured against the glued baseline for a real
/// verdict, not a source pin.
#[test]
fn metric_pair_keeps_its_gap_under_zeroed_item_spacing() {
    let rects = layout_at_width(400.0, |ui, sink| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let glued = ui
            .scope(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Libre").size(11.0).color(MUTED()));
                    ui.label(
                        RichText::new("3500.5 GB")
                            .size(11.0)
                            .strong()
                            .color(TEXT_SOFT()),
                    );
                });
            })
            .response
            .rect;
        let paired = ui
            .scope(|ui| {
                ui.horizontal(|ui| metric_pair(ui, "Libre", "3500.5 GB"));
            })
            .response
            .rect;
        sink.borrow_mut().push(glued);
        sink.borrow_mut().push(paired);
    });
    assert!(
        rects[1].width() >= rects[0].width() + 4.0,
        "metric_pair lost its internal gap: paired={} vs glued={}",
        rects[1].width(),
        rects[0].width()
    );
}

#[test]
fn common_engine_failures_offer_an_actionable_next_step() {
    assert_eq!(
        panels::actionable_log_hint("doctor failed:\nffprobe: missing\nffmpeg: missing"),
        Some(tr("solution.helpers_missing"))
    );
    assert_eq!(
        panels::actionable_log_hint("ERROR: not enough space on destination"),
        Some(tr("solution.no_space"))
    );
    assert_eq!(
        panels::actionable_log_hint("destination is read-only"),
        Some(tr("solution.read_only"))
    );
}

#[test]
fn professional_route_terminology_is_explicit() {
    assert_eq!(tr("role.source"), "Medio original");
    assert_eq!(tr("role.primary"), "Copia principal");
    assert_eq!(tr("role.backup"), "Copia de seguridad");
    assert_eq!(tr("gate.locked_pill"), "Liberación pendiente");
    assert_eq!(tr("board.needs_attention"), "Corrige los avisos de la ruta");
    assert_eq!(
        tr("hero.resolve_route_issues"),
        "Revisa los medios marcados y vuelve a validar"
    );
    assert_eq!(
        tr("board.error.identity_help"),
        "No se pudo identificar el dispositivo. Reconéctalo o vuelve a seleccionarlo."
    );
}

/// The plan panel's stat row ("Shootday / Roll resuelto / Tamaño fuente")
/// at a 1024px window: the Operación column squeezes the horizontal row
/// and the last stat used to wrap letter-by-letter into a vertical strip
/// ("T\na\nm\na\nñ\no…") — unreadable exactly when the operator is
/// checking the plan. Same self-reinforcing wrap `summary_chip` had.
#[test]
fn plan_stats_never_wrap_letter_by_letter_in_a_narrow_operation_column() {
    let width = 360.0;
    let rects = layout_at_width(width, |ui, sink| {
        ui.horizontal(|ui| {
            for (label, value) in [
                ("Shootday", "20260706_EP101_Day05_MU"),
                ("Roll resuelto", "D_CAM_A001"),
                ("Tamaño fuente", "5.4 GB"),
            ] {
                let r = ui.scope(|ui| plan_stat(ui, label, value)).response.rect;
                sink.borrow_mut().push(r);
                ui.add_space(20.0);
            }
        });
    });
    assert_eq!(rects.len(), 3);
    for rect in &rects {
        assert!(
            rect.height() <= 40.0,
            "plan stat wrapped onto extra lines: height={} at width={width}",
            rect.height()
        );
    }
}

/// "✓ existe ✓ escribible" rendered as empty boxes: U+2713 has no glyph
/// in egui's builtin fonts. Since the Apple-typography pass (2026-07-06)
/// the app PREPENDS system SF fonts at startup, so this sweep installs
/// the same definitions `run_app` does — the exact chain the app ships
/// on this machine, Apple faces first, egui builtins as the coverage
/// net. Sweep every ES/EN string (engine output is echoed into the GUI
/// log, so all of them can end up on screen) plus the symbol literals
/// the panels paint directly, so no future key can silently land a
/// tofu character.
#[test]
fn every_ui_string_renders_without_tofu() {
    let ctx = egui::Context::default();
    ctx.set_fonts(fonts::definitions());
    let mut bad: Vec<String> = Vec::new();
    let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
        let font_id = egui::FontId::proportional(13.0);
        let mut check = |origin: &str, text: &str| {
            for c in text.chars() {
                if c == '\n' {
                    continue;
                }
                if !ui.ctx().fonts_mut(|f| f.has_glyph(&font_id, c)) {
                    bad.push(format!("{origin}: U+{:04X} '{c}'", c as u32));
                }
            }
        };
        for (table, name) in [(&crate::strings::ES, "ES"), (&crate::strings::EN, "EN")] {
            for (key, text) in table.iter() {
                check(&format!("{name}:{key}"), text);
            }
        }
        // Symbol literals painted straight from gui.rs (not via tr()).
        for literal in ["×", "★", "…", "—", "·"] {
            check("gui.rs literal", literal);
        }
    });
    bad.sort();
    assert!(
        bad.is_empty(),
        "tofu (glyph missing from the app's font stack) in UI strings:\n{}",
        bad.join("\n")
    );
}

// ============================================================================
// Behavioral hit-test storm (crash hunt, 2026-07-08)
// ============================================================================
//
// Field report: "al clicar en varios botones la app se cierra". Two crash classes,
// both surfacing as the SAME egui panic (`hit_test.rs:365`, `unwrap` on
// `None`): (1) a widget Id collision from a per-item interactive widget in a
// render loop that isn't salted per row, and (2) a degenerate/NaN widget rect
// from an unguarded width/size computation. Both corrupt egui's CROSS-FRAME
// widget-rect cache during render and only panic LATER, inside `hit_test`, on
// the next frame the pointer interacts — which is why the app dies on a click
// far from the culprit widget.
//
// The regression pins in `native_ui_test.rs` are SOURCE GREPS (they assert a
// literal `push_id((...)` is present); they cannot find a NEW collision. This
// harness instead DRIVES the real UI (`NativeApp::body`) through several egui
// frames on one Context with a sweeping pointer, so any surviving collision or
// degenerate rect panics the test exactly as it crashes the app. Hover only
// (no button press) so no widget response fires — the storm exercises layout +
// hit-testing without ever invoking a real action handler (enqueue/save/spawn).

/// Run `render` through `frames` egui passes on a SINGLE Context, hovering a
/// pointer that sweeps the whole `width`×2000 panel. A duplicate widget Id or
/// a degenerate rect mounted on frame N is hit-tested on frame N+1, so a
/// panic from egui's `hit_test` propagates here as a test failure.
fn hit_test_storm<F>(width: f32, height: f32, mut render: F)
where
    F: FnMut(&mut egui::Ui),
{
    let ctx = egui::Context::default();
    configure_style(&ctx);
    ctx.set_fonts(fonts::definitions());
    let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, height));
    // Wrap the UI so a full-area DRAG widget sits behind everything the app
    // renders. The `hit_test.rs:365` crash only fires when the pointer hits a
    // click widget AND a drag widget at once; in the real app that drag widget
    // is the column ScrollArea / a TextEdit, but headless a non-overflowing
    // ScrollArea senses no drag. This guaranteed drag background makes the
    // detector faithful: ANY click widget the app produces whose `rect` holds
    // a NaN (a degenerate coordinate from unguarded manual-rect math — the
    // actual root cause) detonates the same panic here, no matter the width or
    // which button it is. It paints nothing and consumes no layout space.
    let mut frame = |input: egui::RawInput| {
        let _ = ctx.run_ui(input, |ui| {
            ui.set_max_width(width);
            let bg = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, height));
            let _ = ui.interact(bg, egui::Id::new("storm_drag_bg"), egui::Sense::drag());
            render(ui);
        });
    };
    // Warm-up frame so the first hit-test runs against a populated rect cache.
    frame(egui::RawInput {
        screen_rect: Some(screen),
        ..Default::default()
    });
    // Sweep a lattice of HOVER positions. Two detectors run: (1) in debug,
    // egui asserts a NaN `max_rect` the instant a degenerate child Ui is
    // created during render — so even the warm-up frame catches most NaN with
    // no pointer at all; (2) the drag-background + a hovered click widget
    // reproduces the release-only `hit_test.rs:365` path. Hover never fires a
    // widget response, so the storm triggers no real action handler (no file
    // dialog, no config write, no spawned process). A coarse lattice is enough:
    // a NaN rect corrupts the whole column's layout, not one stray pixel.
    let cols = 6usize;
    let rows = 6usize;
    for r in 0..rows {
        for c in 0..cols {
            let pos = egui::pos2(
                width * (c as f32 + 0.5) / cols as f32,
                height * (r as f32 + 0.5) / rows as f32,
            );
            frame(egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::PointerMoved(pos)],
                ..Default::default()
            });
        }
    }
}

/// Un job que no copia debe presentarse por su propia etiqueta de acción, nunca
/// como "Copiando": solo la ingesta usa ese texto.
#[test]
fn non_copy_jobs_are_not_labelled_as_copying() {
    let mut app = NativeApp::new();
    app.current_job_id = Some("job-check".to_string());
    app.current_job_action = Some(NativeAction::ReleaseCheck);
    let status = app.display_status();
    assert!(
        !status.contains(tr("status.copying_pct").split('·').next().unwrap().trim()),
        "un release check se presenta como copia: {status}"
    );
    assert!(
        status.contains(tr("action.release_check")),
        "el status no nombra la acción real: {status}"
    );
    let label = app.progress_label();
    assert_ne!(
        label,
        tr("progress.copying_verifying"),
        "la caption de copia aparece en un job que no copia"
    );

    // El botón hero tiene su propio call site del mismo mislabel: con un
    // job no-copia corriendo mostraba "Copiando…" (visto en vivo tras
    // arreglar los otros dos). Mismo criterio.
    app.current_job_action = Some(NativeAction::ReleaseCheck);
    assert_ne!(
        app.hero_job_label(),
        tr("hero.copying"),
        "el hero dice Copiando… con un job que no copia"
    );

    // Las copias reales conservan su wording de siempre, exacto.
    {
        app.current_job_action = Some(NativeAction::Ingest);
        assert!(
            app.display_status().starts_with("Copiando"),
            "una copia real perdió su wording: {}",
            app.display_status()
        );
        assert_eq!(app.progress_label(), tr("progress.copying_verifying"));
        assert_eq!(app.hero_job_label(), tr("hero.copying"));
    }
}

/// Validation anchor for the storm's detector. The real crash fires when a
/// widget's `rect` carries a NaN (NaN != NaN breaks `close.position(|w| *w ==
/// hit_click)` in `hit_test.rs:365`). This proves the storm actually catches
/// that: a render that emits one NaN-rect click widget MUST make the storm
/// panic. If this ever stops panicking, the detector has gone blind and every
/// "no panic" result below is worthless.
#[test]
fn storm_detects_a_nan_widget_rect() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {})); // silence the expected panic's noise
    let caught = std::panic::catch_unwind(|| {
        hit_test_storm(400.0, 300.0, |ui| {
            let nan = f32::NAN;
            let rect = egui::Rect::from_min_size(egui::pos2(50.0, 50.0), egui::vec2(nan, 30.0));
            let _ = ui.interact(rect, egui::Id::new("NAN_CLICK"), egui::Sense::click());
        });
    });
    std::panic::set_hook(prev);
    assert!(
        caught.is_err(),
        "storm failed to detect a NaN widget rect — the crash detector is blind"
    );
}

/// Build a NativeApp with EVERY panel mounted and populated past the "2+
/// items" thresholds, so a storm exercises the whole UI, not just the default
/// empty view. Any panel left unmounted is a panel the storm cannot vet.
fn fully_mounted_app() -> NativeApp {
    let mut app = NativeApp::new();
    app.locations = (0..6)
        .map(|i| {
            json!({
                "name": format!("CARD_{i}"),
                "path": format!("/Volumes/CARD_{i}"),
                "free_gb": 40.0 + i as f64 * 10.0,
                "total_gb": 500.0,
                "used_pct": 55.0 + i as f64 * 6.0,
            })
        })
        .collect();
    app.ejected.clear();
    app.project_open = true;
    app.project_advanced_open = true;
    app.preset_prompt = Some(String::new());
    // A plan with 2+ roots → plan_panel + render_plan_root + review_panel mount.
    app.current_plan = Some(Plan {
        shootday: "20260708_EP1_Day05".to_string(),
        camera: "B_CAM".to_string(),
        roll: "A001".to_string(),
        source_gb: Some(120.0),
        roots: vec![
            crate::gui_model::PlanRoot {
                role: "source".to_string(),
                root: "/Volumes/CARD_0".to_string(),
                exists: true,
                writable: true,
                free_gb: Some(200.0),
                fits_source: Some(true),
                ..Default::default()
            },
            crate::gui_model::PlanRoot {
                role: "backup".to_string(),
                root: "/Volumes/CARD_1".to_string(),
                exists: true,
                writable: true,
                free_gb: Some(0.0),
                fits_source: Some(false),
                ..Default::default()
            },
        ],
        ..Default::default()
    });
    // A running job with progress whose totals are still ZERO — the exact
    // "just started, totals unknown" state where a `done / total` fraction is
    // 0/0 = NaN. If that NaN reaches an interactive widget rect, the storm
    // detonates.
    app.current_job_id = Some("job-1".to_string());
    app.current_job_action = Some(NativeAction::Ingest);
    app.current_progress = Some(Progress {
        stage: "Copiando".to_string(),
        file: "B_CAM_A001_0001.mxf".to_string(),
        file_index: 0,
        file_count: 0,
        bytes_done: 0,
        bytes_total: 0,
        mbps: 0.0,
        eta_seconds: 0,
    });
    app.review_rows = vec![
        crate::gui_model::ReviewClipRow {
            filename: "B_CAM_A001_0001.mxf".to_string(),
            thumbnail: None,
            circle: false,
            rating: 3,
            note: "ok".to_string(),
        },
        crate::gui_model::ReviewClipRow {
            filename: "B_CAM_A001_0002.mxf".to_string(),
            thumbnail: None,
            circle: true,
            rating: 5,
            note: String::new(),
        },
    ];
    app
}

#[test]
fn route_ready_requires_source_and_primary_while_backup_is_optional() {
    let mut app = NativeApp::new();
    app.config["source"] = json!("/Volumes/CARD");
    app.config["root"] = json!("/Volumes/PRIMARY/DEMO_FILM");
    app.config["root2"] = json!("");
    app.config["copy_plan_b"] = json!(true);

    assert!(app.route_ready());

    app.config["root2"] = json!("/Volumes/BACKUP/DEMO_FILM");
    assert!(app.route_ready());

    app.config["root"] = json!("");
    assert!(!app.route_ready());

    app.config["root"] = json!("/Volumes/PRIMARY/DEMO_FILM");
    app.config["source"] = json!("");
    assert!(!app.route_ready());
}

#[test]
fn visual_route_status_stays_incomplete_until_assigned_media_is_physically_verified() {
    let mut app = NativeApp::new();
    app.config["source"] = json!("/Volumes/CARD");
    app.config["root"] = json!("/Volumes/PRIMARY/DEMO_FILM");
    app.config["root2"] = json!("");
    app.config["copy_plan_b"] = json!(true);
    app.locations = vec![
        json!({
            "name": "CARD",
            "path": "/Volumes/CARD",
            "project_path": "/Volumes/CARD"
        }),
        json!({
            "name": "PRIMARY",
            "path": "/Volumes/PRIMARY",
            "project_path": "/Volumes/PRIMARY/DEMO_FILM"
        }),
    ];

    assert!(
        app.route_ready(),
        "backup must remain optional for engine readiness"
    );
    assert!(
        !app.physical_route_ready(),
        "missing stable physical identities must keep the visual route blocked"
    );
    assert!(!app.headline_facts().route_ready);
    let board = disk_assignment_board_model(&app.config, &app.locations, &app.path_overrides);
    assert!(
        panels::required_board_roles_assigned(&board),
        "assigned-but-unverified media need recovery copy, not assignment copy"
    );
    assert_eq!(panels::route_endpoint_color(&board.source), WARN());
    assert_eq!(panels::route_endpoint_color(&board.primary), WARN());
    assert_eq!(app.display_status(), tr("status.route_incomplete"));
    assert_eq!(app.display_status_color(), WARN());

    app.locations[0]["stable_id"] = json!("media-card-001");
    app.locations[1]["stable_id"] = json!("primary-ssd-001");
    assert!(app.physical_route_ready());
    let board = disk_assignment_board_model(&app.config, &app.locations, &app.path_overrides);
    assert_eq!(panels::route_endpoint_color(&board.source), ACCENT());
    assert_eq!(panels::route_endpoint_color(&board.primary), ACCENT());
    assert_eq!(app.display_status(), tr("status.route_ready"));
    assert_eq!(app.display_status_color(), ACCENT());
}

/// THE HUNT: drive the real, fully-mounted UI through a pointer storm across
/// the whole legal width range AND pathologically narrow widths. If any panel
/// computes a degenerate (NaN / non-finite) widget rect from unguarded
/// manual-rect math, the storm detonates egui's hit_test exactly as clicking a
/// button crashes the app. Must run clean at every width.
#[test]
fn storm_over_full_ui_never_produces_a_degenerate_rect() {
    // The real window range (1024 min, 1440 default) plus the stacked
    // threshold and a couple of pathological narrows to flush width-driven
    // degeneracies. Each width rebuilds the app so state never bleeds across.
    for &w in &[1440.0, 1024.0, 700.0, 200.0] {
        let mut app = fully_mounted_app();
        hit_test_storm(w, 700.0, |ui| {
            let mut frame = eframe::Frame::_new_kittest();
            eframe::App::ui(&mut app, ui, &mut frame);
        });
    }
}

/// The same storm over the controls that move, in every state they have.
#[test]
fn storm_over_the_moving_controls_never_produces_a_degenerate_rect() {
    for &w in &[1440.0, 1024.0, 200.0, 20.0] {
        let mut app = fully_mounted_app();
        app.pending_undo = Some(stop::PendingUndo {
            job_id: "job-1".to_string(),
            text: "3 files".to_string(),
        });
        hit_test_storm(w, 700.0, |ui| {
            app.header(ui, false);
            app.footer(ui);
            for face in [panels::HeroFace::Copying, panels::HeroFace::Verified] {
                for morph in [0.0, 0.5, 1.0] {
                    ui.push_id((face as u8, morph.to_string()), |ui| {
                        app.hero_progress(ui, egui::vec2(w, 44.0), face, morph, Some("Queue"));
                    });
                }
            }
            hold_button(ui, "hold", "Hold", OK(), ACCENT_INK, 150.0);
            switch_toggle(ui, "switch", true, "Test");
            segmented_control(ui, "segments", &["A", "B", "C"], "B");
            app.undo_modal(ui.ctx());
        });
    }
}

/// Choosing a card in the window must recognise the project's own cameras, not
/// only the built-in names.
#[test]
fn choosing_a_source_detects_the_project_cameras() {
    let card = tempfile::tempdir().unwrap();
    for index in 1..=2 {
        std::fs::write(card.path().join(format!("KOMODO_{index:04}.MOV")), b"x").unwrap();
    }
    let mut app = NativeApp::new();
    app.project_form.cameras = "KOMODO, VENICE".into();
    app.assign_path("source", &card.path().to_string_lossy());
    assert_eq!(app.config["camera"], "KOMODO");
}

/// Drive real frames with a pointer: `script` gives, per frame, whether the
/// button is down at `at`. Returns how many frames the control fired on.
fn press_frames(
    at: egui::Pos2,
    script: &[bool],
    mut control: impl FnMut(&mut egui::Ui) -> bool,
) -> usize {
    let ctx = egui::Context::default();
    configure_style(&ctx);
    ctx.set_fonts(fonts::definitions());
    let mut down = false;
    let mut fired = 0;
    for (n, want) in std::iter::once(&false).chain(script).enumerate() {
        let mut events = vec![egui::Event::PointerMoved(at)];
        if *want != down {
            down = *want;
            events.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: down,
                modifiers: egui::Modifiers::NONE,
            });
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 200.0),
            )),
            time: Some(n as f64 * 0.05),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| fired += usize::from(control(ui)));
    }
    fired
}

#[test]
fn releasing_a_card_needs_a_hold_not_a_click() {
    let control = |ui: &mut egui::Ui| hold_button(ui, "t", "Hold", OK(), ACCENT_INK, 200.0);
    let at = egui::pos2(60.0, 16.0);
    let click = [true, true, false, false];
    assert_eq!(press_frames(at, &click.repeat(10), control), 0, "clicks");
    assert_eq!(press_frames(at, &[true; 60], control), 1, "one full hold");
    assert_eq!(
        press_frames(egui::pos2(700.0, 150.0), &[true; 60], control),
        0,
        "held somewhere else"
    );
}

#[test]
fn the_ingest_button_is_green_only_for_a_verified_copy() {
    let mut app = NativeApp::new();
    assert_eq!(app.hero_face(), panels::HeroFace::Button);

    app.current_job_id = Some("job-1".to_string());
    app.current_job_action = Some(NativeAction::Ingest);
    app.current_progress = Some(Progress {
        stage: "copy".to_string(),
        file: String::new(),
        file_index: 1,
        file_count: 1,
        bytes_done: 10,
        bytes_total: 10,
        mbps: 0.0,
        eta_seconds: 0,
    });
    app.verified_at = Some(Instant::now());
    assert_eq!(app.hero_face(), panels::HeroFace::Copying, "100% of bytes");

    app.current_job_action = Some(NativeAction::ReleaseCheck);
    assert_eq!(app.hero_face(), panels::HeroFace::Button, "not a copy");

    app.current_job_id = None;
    assert_eq!(app.hero_face(), panels::HeroFace::Button, "not verified");
}

#[test]
fn the_pill_glides_between_cells_and_never_leaves_the_row() {
    let cell = |x: f32| egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(10.0, 5.0));
    let cells = [cell(0.0), cell(20.0), cell(40.0)];
    assert_eq!(pill_rect(&cells, 1.5), cell(30.0));
    assert_eq!(pill_rect(&cells, 9.0), cells[2]);
    assert_eq!(pill_rect(&cells, f32::NAN), cells[0]);
}

/// An app with a full route whose disks are on the board and identified.
fn routed_app(backup: bool) -> NativeApp {
    let mut app = NativeApp::new();
    app.config["source"] = json!("/Volumes/CARD");
    app.config["root"] = json!("/Volumes/PRIMARY/DEMO_FILM");
    app.config["root2"] = json!(if backup {
        "/Volumes/BACKUP/DEMO_FILM"
    } else {
        ""
    });
    app.locations = ["CARD", "PRIMARY", "BACKUP"]
        .iter()
        .map(|name| {
            json!({
                "name": name,
                "path": format!("/Volumes/{name}"),
                "project_path": format!("/Volumes/{name}/DEMO_FILM"),
                "stable_id": format!("id-{name}"),
                "free_gb": 100.0,
                "total_gb": 512.0,
                "free_bytes": json!(100_000_000_000u64),
                "total_bytes": json!(512_000_000_000u64),
            })
        })
        .collect();
    app.locations[0]["project_path"] = json!("/Volumes/CARD");
    app.last_job_poll = Instant::now() + Duration::from_secs(3600);
    app.last_location_refresh = app.last_job_poll;
    app
}

/// Settle an ingest the way the poll does.
fn settle_ingest(app: &mut NativeApp, status: &str, log: &str) {
    app.current_job_action = Some(NativeAction::Ingest);
    app.log = log.to_string();
    app.apply_job_status(status, "job-1");
    app.current_job_id = None;
}

/// Every text painted in a frame of `size`: what it says, where its box is,
/// the size and colour of each run, and whether it is inside the clip.
struct Painted {
    text: String,
    rect: egui::Rect,
    runs: Vec<(f32, Color32)>,
}

fn painted_texts(size: egui::Vec2, mut render: impl FnMut(&mut egui::Ui)) -> Vec<Painted> {
    fn collect(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<Painted>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, clip, out)),
            egui::Shape::Text(text) => {
                let rect = text.visual_bounding_rect();
                if !clip.contains_rect(rect.shrink(1.0)) || text.galley.text().trim().is_empty() {
                    return;
                }
                let runs = text
                    .galley
                    .job
                    .sections
                    .iter()
                    .map(|section| {
                        let color = text.override_text_color.unwrap_or(section.format.color);
                        let color = if color == Color32::PLACEHOLDER {
                            text.fallback_color
                        } else {
                            color
                        };
                        (section.format.font_id.size, color)
                    })
                    .collect();
                out.push(Painted {
                    text: text.galley.text().to_string(),
                    rect,
                    runs,
                });
            }
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    configure_style(&ctx);
    ctx.set_fonts(fonts::definitions());
    let mut painted = Vec::new();
    // The second and later frames are the settled ones: the footer and the
    // animations measure themselves in the first.
    for frame in 0..40 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(f64::from(frame) * 0.05),
            ..Default::default()
        };
        let output = ctx.run_ui(input, |ui| render(ui));
        painted.clear();
        for clipped in &output.shapes {
            collect(&clipped.shape, clipped.clip_rect, &mut painted);
        }
    }
    painted
}

/// The whole window, header and footer included.
fn painted_window(app: &mut NativeApp, size: egui::Vec2) -> Vec<Painted> {
    let mut frame = eframe::Frame::_new_kittest();
    painted_texts(size, |ui| eframe::App::ui(app, ui, &mut frame))
}

fn shows(painted: &[Painted], needle: &str) -> bool {
    painted.iter().any(|text| text.text.contains(needle))
}

#[test]
fn a_failed_ingest_looks_failed_whatever_the_words_say() {
    let mut app = routed_app(true);
    settle_ingest(
        &mut app,
        "failed",
        "ERROR: VERIFY MISMATCH src xxh64=1 dst xxh64=2",
    );
    // English, Spanish or anything else: the tone is not read from the text.
    app.status = "Job failed".to_string();
    assert_eq!(app.status_tone(), StatusTone::Fail);
    assert_eq!(app.display_status(), tr("status.fail_short"));
    assert_eq!(app.display_status_color(), FAIL());

    settle_ingest(&mut app, "missing", "");
    assert_eq!(app.status_tone(), StatusTone::Fail, "unknown is not good");
}

#[test]
fn a_failure_stays_until_it_is_dealt_with() {
    let mut app = routed_app(true);
    settle_ingest(
        &mut app,
        "failed",
        "ERROR: VERIFY MISMATCH src xxh64=1 dst xxh64=2",
    );
    app.set_status(StatusTone::Warn, tr("status.kept"));
    assert_eq!(
        app.status_tone(),
        StatusTone::Fail,
        "after keeping the copy"
    );
    let (tone, text) = app.notice().unwrap();
    assert_eq!(tone, StatusTone::Fail);
    assert!(text.contains("VERIFY MISMATCH"), "{text}");
    assert!(text.contains(tr("status.kept")), "{text}");
    app.set_status(StatusTone::Idle, "another setting");
    app.clear_plan();
    assert_eq!(app.status_tone(), StatusTone::Fail, "after moving a switch");

    settle_ingest(&mut app, "finished", "");
    assert_eq!(app.status_tone(), StatusTone::Ok, "a good retry clears it");

    settle_ingest(&mut app, "failed", "ERROR: x");
    app.assign_path("source", "/Volumes/CARD");
    assert!(app.ingest_failed(), "the same card again");
    app.assign_path("source", "/Volumes/OTHER_CARD");
    assert!(!app.ingest_failed(), "another card");
    settle_ingest(&mut app, "failed", "ERROR: x");
    app.clear_path("source");
    assert!(!app.ingest_failed(), "another card, another story");
    settle_ingest(&mut app, "failed", "ERROR: x");
    app.reset_session_state();
    assert!(!app.ingest_failed(), "a new session starts clean");
}

#[test]
fn a_stopped_ingest_never_looks_ready() {
    let mut app = routed_app(true);
    settle_ingest(&mut app, "cancelled", "");
    app.set_status(StatusTone::Idle, "another setting");
    assert_eq!(app.status_tone(), StatusTone::Warn);
    assert_eq!(app.display_status(), tr("job.status_cancelled"));
    assert!(app.notice().unwrap().1.contains(tr("hero.ingest_stopped")));
}

/// The errors are the ones the engine really prints, copied from failed runs.
#[test]
fn the_advice_matches_what_went_wrong() {
    let command = "Comando:\n\"onset-offload\" \"--source\" \"/Volumes/ERROR missing\"\n\n";
    let failure = |output: &str| {
        let mut app = routed_app(true);
        settle_ingest(&mut app, "failed", &format!("{command}{output}"));
        match app.ingest_outcome {
            Some(IngestOutcome::Failed { reason, hint }) => (reason, hint),
            other => panic!("{other:?}"),
        }
    };
    for (error, hint) in [
        (
            "ERROR: La copia registró 2 fallos: NO liberar tarjeta\nA001_C001.mov: existe distinto; usa --overwrite",
            "solution.other_file",
        ),
        (
            "ERROR: Copy reported 1 failures: do NOT release the card\nA001_C002.mov: lectura del origen fallida: Permission denied (os error 13)",
            "solution.card_read",
        ),
        (
            "ERROR: La copia registró 1 fallos: NO liberar tarjeta\na.mov: No space left on device (os error 28)",
            "solution.no_space",
        ),
        (
            "ERROR: NO SE PUEDE INGESTAR: la tarjeta (0.0 GB) no cabe en /Volumes/P (0.0 GB libres). Libera espacio o usa otro disco.",
            "solution.no_space",
        ),
        (
            "ERROR: read-only destination: /Volumes/P — repair the disk (fsck) or choose another destination",
            "solution.read_only",
        ),
        (
            "ERROR: output ya existe y no esta vacio; usa --force: /Volumes/P/CameraReport",
            "solution.reports_exist",
        ),
        (
            "ERROR: doctor failed:\nsource: missing: /Volumes/CARD",
            "solution.source_missing",
        ),
        (
            "ERROR: doctor failed:\nffprobe: missing\nffmpeg: missing",
            "solution.helpers_missing",
        ),
        (
            "ERROR: ASC MHL verify failed on /Volumes/P: missing=0 mismatch=1 size=0 extra=0",
            "solution.copy_differs",
        ),
        (
            "ERROR: INCOMPLETO en /Volumes/P: faltan 2 archivo(s)",
            "solution.copy_differs",
        ),
        (
            "ERROR: SOURCE READ UNSTABLE: a.mov",
            "solution.card_unreliable",
        ),
        (
            "ERROR: Input/output error (os error 5)",
            "solution.disk_gone",
        ),
    ] {
        // A warning on the way and the closing banner do not decide.
        let (reason, advice) = failure(&format!(
            "AVISO: ffmpeg missing\n{}\n{error}\n",
            tr("engine.release_fail_banner")
        ));
        assert_eq!(reason.as_deref(), Some(error));
        assert_eq!(advice, Some(tr(hint)), "{error}");
    }
    let (_, advice) = failure("ERROR: something new\n");
    assert_eq!(advice, None, "no advice is better than a guess");
    assert_eq!(failure(""), (None, None), "the command is not a failure");
    assert_eq!(
        log_hint("ffprobe: missing\nffmpeg: missing"),
        Some(tr("solution.helpers_missing")),
        "the preflight list has no ERROR line"
    );
}

#[test]
fn the_log_is_coloured_in_both_languages() {
    for (line, severity) in [
        ("ERROR: x", LogSeverity::Fail),
        ("ERROR: 0 bytes", LogSeverity::Fail),
        ("failed : 0", LogSeverity::Plain),
        ("failed : 2", LogSeverity::Fail),
        ("do NOT release the card", LogSeverity::Fail),
        ("AVISO: x", LogSeverity::Warn),
        ("WARNING: x", LogSeverity::Warn),
        ("Workflow OK", LogSeverity::Ok),
        ("copied : 12", LogSeverity::Plain),
    ] {
        assert_eq!(log_severity(line), severity, "{line}");
    }
}

#[test]
fn the_verified_message_counts_the_real_destinations() {
    let mut app = routed_app(false);
    app.config["roll"] = json!("auto");
    assert_eq!(app.verified_caption(), tr("hero.verified_on_one"));
    app.config["root2"] = json!("/Volumes/BACKUP/DEMO_FILM");
    app.config["roll"] = json!("A001");
    assert_eq!(
        app.verified_caption(),
        format!("A001 · {}", tr("hero.verified_on_two"))
    );
}

#[test]
fn the_plan_does_not_ask_for_disks_that_are_assigned() {
    let mut app = routed_app(false);
    assert_eq!(app.plan_hint_key(), "plan.ready_hint");
    app.config["root"] = json!("");
    assert_eq!(app.plan_hint_key(), "plan.empty_hint");
}

#[test]
fn stop_and_the_failure_are_on_the_first_screen() {
    for size in [egui::vec2(1440.0, 900.0), egui::vec2(1024.0, 700.0)] {
        let mut app = routed_app(true);
        app.current_job_id = Some("job-1".to_string());
        app.current_job_action = Some(NativeAction::Ingest);
        app.current_progress = Some(Progress {
            stage: "copy".to_string(),
            file: "A001_C003.mov".to_string(),
            file_index: 3,
            file_count: 8,
            bytes_done: 37,
            bytes_total: 100,
            mbps: 412.0,
            eta_seconds: 384,
        });
        let progress = app.current_progress.clone().unwrap();
        let painted = painted_window(&mut app, size);
        for needle in [
            tr("job.stop"),
            &progress.mbps_label(),
            &progress.eta_label(),
        ] {
            assert!(shows(&painted, needle), "{needle} at {size:?}");
        }

        let mut app = routed_app(true);
        settle_ingest(
            &mut app,
            "failed",
            "ERROR: a.mov: VERIFY MISMATCH src 1 dst 2",
        );
        let painted = painted_window(&mut app, size);
        assert!(!shows(&painted, "VERIFY MISMATCH"));
        assert!(app.log.contains("VERIFY MISMATCH"));
        for needle in ["a.mov", tr("hero.see_log"), tr("hero.retry_action")] {
            assert!(shows(&painted, needle), "{needle} at {size:?}");
        }
    }
}

#[test]
fn no_text_is_smaller_than_12_points() {
    let mut app = fully_mounted_app();
    app.fold_log_open = true;
    let painted = painted_window(&mut app, egui::vec2(1440.0, 4000.0));
    assert!(painted.len() > 40, "only {} texts painted", painted.len());
    for text in &painted {
        if text.text == "OFFLOAD" {
            continue; // part of the logo
        }
        for (size, _) in &text.runs {
            assert!(
                *size >= 12.0,
                "{size} pt: {:?} at {:?}",
                text.text,
                text.rect
            );
        }
    }
}

fn contrast(text: Color32, background: Color32) -> f32 {
    let luminance = |color: Color32| {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
    };
    let (a, b) = (luminance(text), luminance(background));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn coloured_text_is_readable_in_both_themes() {
    let before = current_theme();
    let mut low = Vec::new();
    for (name, theme) in [("light", Theme::Light), ("dark", Theme::Dark)] {
        set_current_theme(theme);
        for (color_name, color) in [
            ("ok", OK()),
            ("warn", WARN()),
            ("fail", FAIL()),
            ("accent", ACCENT()),
            ("muted", MUTED()),
            ("soft", TEXT_SOFT()),
        ] {
            for surface in [SURFACE_1(), SURFACE_2()] {
                // 34 is the strongest tint that carries text of its own colour.
                for alpha in [0, 34] {
                    if alpha > 0 && matches!(color_name, "muted" | "soft") {
                        continue; // greys are only written on plain panels
                    }
                    let background = surface.blend(tint(color, alpha));
                    let ratio = contrast(ink(color), background);
                    if ratio < 4.5 {
                        low.push(format!("{name} {color_name} tint {alpha}: {ratio:.2}"));
                    }
                }
            }
        }
    }
    set_current_theme(before);
    assert!(low.is_empty(), "{low:#?}");
}

/// The four semantic colours are for fills. Written as they are, two of them
/// cannot be read on the light theme.
#[test]
fn no_text_uses_a_fill_colour_on_the_light_theme() {
    set_current_theme(Theme::Light);
    let mut wrong = Vec::new();
    let mut warned = routed_app(true);
    warned.locations[1]["stable_id"] = json!("");
    warned.log = "ERROR: x\nAVISO: y\nWorkflow OK".to_string();
    let mut failed = routed_app(true);
    settle_ingest(&mut failed, "failed", "ERROR: x");
    let mut verified = routed_app(true);
    verified.copy_verified = true;
    verified.verified_identity = verified.current_gate_identity().ok();
    verified.release_gate_clear = true;
    let mut released = routed_app(true);
    released.released = true;
    for (name, mut app) in [
        ("mounted", fully_mounted_app()),
        ("warned", warned),
        ("failed", failed),
        ("verified", verified),
        ("released", released),
        ("empty", NativeApp::new()),
    ] {
        app.last_job_poll = Instant::now() + Duration::from_secs(3600);
        app.fold_log_open = true;
        for text in painted_window(&mut app, egui::vec2(1440.0, 4000.0)) {
            if text.text.trim() == "·" {
                continue; // a separator, not something to read
            }
            for (_, color) in &text.runs {
                if color.a() < 255 || [OK(), WARN(), FAIL(), ACCENT(), FAINT()].contains(color) {
                    wrong.push(format!("{name}: {:?} {color:?}", text.text));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_next_card_in_the_queue_does_not_hide_a_failed_one() {
    let mut app = routed_app(true);
    settle_ingest(&mut app, "failed", "ERROR: x");
    app.failed_source = Some("/Volumes/CARD".to_string());
    app.attach_queued_ingest("job-2".to_string());
    let painted = painted_window(&mut app, egui::vec2(1440.0, 900.0));
    let notice = trf("hero.failed_before", &[("source", "/Volumes/CARD")]);
    assert!(shows(&painted, &notice));
}

// ─────────────────────────────────────────────────────────────────────
// Rediseño 2026-12 (spec `docs/decisions/0004-ui-redesign.md`): las
// pruebas se escribieron en rojo contra el código anterior y sólo pasan
// con la propuesta implementada. Cada una nombrada en el Mission packet.
// ─────────────────────────────────────────────────────────────────────

/// Escala tipográfica aprobada: sólo estos tamaños pueden pintarse. El
/// drift viejo (12/14/16/27 pt) es justo lo que esto vigila.
const TYPE_SCALE: [f32; 4] = [13.0, 15.0, 18.0, 22.0];

fn copying_app() -> NativeApp {
    let mut app = routed_app(true);
    app.active_route = Some(IntakeRoute::from_config(&app.config));
    app.current_job_id = Some("job-1".to_string());
    app.current_job_action = Some(NativeAction::Ingest);
    app.current_progress = Some(Progress {
        stage: "copy".to_string(),
        file: "A001_C003_1217AB.mov".to_string(),
        file_index: 3,
        file_count: 8,
        bytes_done: 37,
        bytes_total: 100,
        mbps: 412.0,
        eta_seconds: 360,
    });
    app
}

fn failed_app() -> NativeApp {
    let mut app = routed_app(true);
    settle_ingest(
        &mut app,
        "failed",
        "ERROR: VERIFY MISMATCH src xxh64=1 dst xxh64=2",
    );
    app
}

#[test]
fn every_painted_text_size_is_on_the_type_scale() {
    for mut app in [routed_app(true), copying_app(), failed_app()] {
        let painted = painted_window(&mut app, egui::vec2(1440.0, 900.0));
        for p in &painted {
            for (size, _) in &p.runs {
                assert!(
                    TYPE_SCALE.contains(size),
                    "'{}' se pinta a {} pt, fuera de la escala 13/15/18/22",
                    p.text,
                    size
                );
            }
        }
    }
}

#[test]
fn the_percentage_is_painted_exactly_once_while_copying() {
    let mut app = copying_app();
    let painted = painted_window(&mut app, egui::vec2(1440.0, 900.0));
    let hits: Vec<&str> = painted
        .iter()
        .filter(|p| p.text.contains("37"))
        .map(|p| p.text.as_str())
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "el porcentaje debe aparecer una sola vez, dentro del botón: {hits:?}"
    );
}

#[test]
fn the_layout_survives_150_zoom_on_the_minimum_window() {
    // 1024×700 al 1.5× dejan un presupuesto de 683×467 puntos.
    let size = egui::vec2(683.0, 467.0);
    let mut ready = routed_app(true);
    let painted = painted_window(&mut ready, size);
    assert!(
        shows(&painted, "libres de"),
        "la capacidad se corta al 150%"
    );
    assert!(
        shows(&painted, "verificar"),
        "la acción principal se sale de pantalla al 150%"
    );
    let mut copying = copying_app();
    let painted = painted_window(&mut copying, size);
    assert!(shows(&painted, "Detener"), "Detener se sale al 150%");
}

#[test]
fn fill_and_ink_pairs_meet_wcag_contrast() {
    for theme in [Theme::Dark, Theme::Light] {
        set_current_theme(theme);
        let name = if theme == Theme::Light {
            "light"
        } else {
            "dark"
        };
        let pairs = [
            (ACCENT(), ACCENT_INK),
            (OK_FILL(), ACCENT_INK),
            (FAIL_FILL(), ACCENT_INK),
            (TEXT(), BG_0()),
            (MUTED(), SURFACE_1()),
            (MUTED(), BG_0()),
            (TEXT(), SURFACE_3()),
        ];
        for (fill, ink) in pairs {
            assert!(
                contrast_ratio(fill, ink) >= 4.5,
                "{name}: {fill:?} sobre {ink:?} da {:.2}, bajo 4.5",
                contrast_ratio(fill, ink)
            );
        }
    }
    set_current_theme(Theme::Dark);
}

fn luminance(c: Color32) -> f64 {
    let lin = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
}

fn contrast_ratio(a: Color32, b: Color32) -> f64 {
    let (hi, lo) = (
        luminance(a).max(luminance(b)),
        luminance(a).min(luminance(b)),
    );
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn headline_state_is_a_value_not_a_text() {
    let facts =
        |copying: bool, failed: bool, verified: bool, released: bool, ready: bool| HeadlineFacts {
            copying,
            failed,
            stopped: false,
            verified,
            released,
            route_ready: ready,
            gate_clear: true,
        };
    assert_eq!(
        headline_state(&facts(false, false, false, false, false)).tone,
        HeadlineTone::Neutral
    );
    assert_eq!(
        headline_state(&facts(false, false, false, false, true)).tone,
        HeadlineTone::Accent
    );
    assert_eq!(
        headline_state(&facts(true, false, false, false, true)).tone,
        HeadlineTone::Accent
    );
    assert_eq!(
        headline_state(&facts(false, true, false, false, true)).tone,
        HeadlineTone::Fail
    );
    assert_eq!(
        headline_state(&facts(false, false, true, false, true)).tone,
        HeadlineTone::Ok
    );
    assert_eq!(
        headline_state(&facts(false, false, true, true, true)).icon,
        HeadIcon::ShieldCheck
    );
    // El texto pintado no puede mandar sobre el estado: un status FAIL
    // sobre una ruta sana sigue leyendo como «listo».
    let mut app = routed_app(true);
    app.set_status(StatusTone::Fail, "ERROR nothing is wrong");
    let h = headline_state(&app.headline_facts());
    assert_eq!(h.tone, HeadlineTone::Accent);
    assert_eq!(h.title_key, "hero.ready_title");
}

#[test]
fn window_size_round_trips_and_never_touches_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("window.json");
    assert_eq!(window::load_window_size(&path), None);
    window::save_window_size(&path, [1280.0, 800.0]).unwrap();
    assert_eq!(window::load_window_size(&path), Some([1280.0, 800.0]));
    // Basura o fichero truncado: nunca revienta la app, lee como «desconocido».
    std::fs::write(&path, b"{not json").unwrap();
    assert_eq!(window::load_window_size(&path), None);
    // Bajo el mínimo se clamp, nunca se guarda en crudo.
    window::save_window_size(&path, [10.0, 10.0]).unwrap();
    assert_eq!(window::load_window_size(&path), Some([1024.0, 700.0]));
    // El tamaño vive en su propio fichero: config.json no se toca.
    let config = dir.path().join("config.json");
    std::fs::write(&config, b"{\"lang\":\"es\"}").unwrap();
    window::save_window_size(&dir.path().join("window.json"), [1440.0, 900.0]).unwrap();
    assert_eq!(std::fs::read(&config).unwrap(), b"{\"lang\":\"es\"}");
}

#[test]
fn shortcuts_map_to_exactly_ingest_and_stop() {
    let hit = |key: egui::Key, modifiers: egui::Modifiers| -> Option<ShortcutAction> {
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts::definitions());
        let mut out = None;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            events: vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| out = shortcut_from_input(ui.ctx()));
        out
    };
    assert_eq!(
        hit(egui::Key::Enter, egui::Modifiers::COMMAND),
        Some(ShortcutAction::Ingest)
    );
    assert_eq!(
        hit(egui::Key::Period, egui::Modifiers::COMMAND),
        Some(ShortcutAction::Stop)
    );
    assert_eq!(hit(egui::Key::Enter, egui::Modifiers::NONE), None);
    assert_eq!(hit(egui::Key::Period, egui::Modifiers::NONE), None);
    assert_eq!(
        hit(
            egui::Key::R,
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT
        ),
        None,
        "liberar y deshacer no pueden tener atajo"
    );
    // Exhaustivo: añadir una variante rompe este match (y con él, la guarda).
    fn names(a: ShortcutAction) -> &'static str {
        match a {
            ShortcutAction::Ingest => "ingest",
            ShortcutAction::Stop => "stop",
        }
    }
    assert_eq!(names(ShortcutAction::Ingest), "ingest");
}

#[test]
fn workspace_keeps_progress_and_journal_in_bounds() {
    for (w, h) in [(1440., 900.), (1200., 750.), (1024., 700.), (682., 466.)] {
        let painted = painted_window(&mut copying_app(), egui::vec2(w, h));
        let find = |label: &str| {
            painted
                .iter()
                .find(|p| p.text.contains(label))
                .unwrap_or_else(|| panic!("{w}: missing {label}"))
        };
        let speed = find("412").rect;
        let edge = if w >= 1200. { w - panels::ASIDE_W } else { w };
        assert!(
            speed.height() < 24. && speed.bottom() < h / 2. && speed.right() <= edge,
            "{w} {speed:?}"
        );
        assert!(find(tr("job.stop")).rect.right() <= w);
        if w >= 1200. {
            assert!(find(tr("panel.journal")).rect.left() >= edge);
        }
    }
}

#[test]
fn connected_disks_wrap_before_the_journal() {
    let mut app = routed_app(true);
    app.config["source"] = json!("");
    app.config["root"] = json!("");
    app.config["root2"] = json!("");
    app.locations = (0..6)
        .map(|i| {
            let mut disk = app.locations[0].clone();
            let name = format!("CAMERA_CARD_{i}");
            disk["name"] = json!(name);
            disk["path"] = json!(format!("/Volumes/{name}"));
            disk["project_path"] = disk["path"].clone();
            disk["stable_id"] = json!(name);
            disk
        })
        .collect();
    let painted = painted_window(&mut app, egui::vec2(1440., 900.));
    let cards: Vec<_> = painted
        .iter()
        .filter(|p| p.text.starts_with("CAMERA_CARD_"))
        .collect();
    assert_eq!(cards.len(), 6);
    for card in cards {
        assert!(
            card.rect.right() < 1440. - panels::ASIDE_W,
            "{} {:?}",
            card.text,
            card.rect
        );
    }
}

#[test]
fn empty_slots_do_not_announce_a_ready_route() {
    let mut app = routed_app(true);
    for key in ["source", "root", "root2"] {
        app.config[key] = json!("");
    }
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    configure_style(&ctx);
    ctx.set_fonts(fonts::definitions());
    let mut frame = eframe::Frame::_new_kittest();
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1440., 900.),
            )),
            ..Default::default()
        },
        |ui| eframe::App::ui(&mut app, ui, &mut frame),
    );
    let tree = output.platform_output.accesskit_update.unwrap();
    let labels: Vec<_> = tree.nodes.iter().filter_map(|(_, n)| n.label()).collect();
    assert!(!labels.iter().any(|l| l.contains(tr("board.ready"))));
    assert_eq!(
        labels
            .iter()
            .filter(|l| l.contains(tr("route.unassigned")))
            .count(),
        3
    );
}

#[test]
fn offload_guide_follows_the_required_slots_and_keeps_the_action_visible() {
    let mut app = routed_app(false);
    let size = egui::vec2(1024.0, 700.0);
    for (source, root, title, summary) in [
        ("", "", "hero.empty_title", "guide.both"),
        ("/Volumes/CARD", "", "guide.destination", "guide.primary"),
        (
            "",
            "/Volumes/PRIMARY/DEMO_FILM",
            "hero.empty_title",
            "guide.source",
        ),
        (
            "/Volumes/CARD",
            "/Volumes/PRIMARY/DEMO_FILM",
            "hero.ready_title",
            "guide.single",
        ),
    ] {
        app.config["source"] = json!(source);
        app.config["root"] = json!(root);
        let screen = painted_window(&mut app, size);
        assert!(
            shows(&screen, &trf(title, &[("source", "CARD")])),
            "{title}"
        );
        assert!(shows(&screen, tr(summary)), "{summary}");
        let button = screen
            .iter()
            .find(|t| t.text.contains(tr("hero.ready_action")))
            .unwrap();
        assert!(button.rect.center().x > size.x * 0.65);
    }
    app.locations[1]["stable_id"] = json!("id-CARD");
    let blocked = painted_window(&mut app, size);
    assert!(shows(&blocked, tr("guide.blocked")));
    assert!(!app.headline_facts().route_ready);
}

#[test]
fn each_media_prompt_opens_the_picker_without_assigning_media() {
    for size in [egui::vec2(1024., 700.), egui::vec2(682., 467.)] {
        for prompt in [
            "board.source_empty",
            "board.primary_empty",
            "board.backup_empty",
        ] {
            let mut app = routed_app(false);
            app.config["source"] = json!("");
            app.config["root"] = json!("");

            let at = painted_window(&mut app, size)
                .into_iter()
                .find(|t| t.text == tr(prompt))
                .unwrap()
                .rect
                .center();
            let ctx = egui::Context::default();
            configure_style(&ctx);
            ctx.set_fonts(fonts::definitions());
            let mut frame = eframe::Frame::_new_kittest();
            for n in 0..10 {
                let mut events = vec![egui::Event::PointerMoved(at)];
                if n == 5 || n == 6 {
                    events.push(egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed: n == 5,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events,
                    time: Some(n as f64 * 0.05),
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| eframe::App::ui(&mut app, ui, &mut frame));
            }
            assert!(egui::Popup::is_any_open(&ctx));
            assert!(!app.any_role_assigned());
        }
    }
}

#[test]
fn offload_summary_keeps_both_destinations_in_the_footer() {
    let mut app = routed_app(true);
    app.config["camera"] = json!("TEST_CAM");
    app.config["roll"] = json!("TEST_CAM_A005");
    for copying in [false, true] {
        if copying {
            app = copying_app();
        }
        for size in [egui::vec2(1440., 900.), egui::vec2(682., 467.)] {
            let paint = painted_window(&mut app, size);
            for name in if copying {
                ["PRIMARY", "BACKUP", "A001_C003_1217AB.mov"]
            } else {
                ["PRIMARY", "BACKUP", "TEST_CAM_A005"]
            } {
                assert!(
                    paint
                        .iter()
                        .any(|t| t.rect.center().y > size.y - 104. && t.text.contains(name)),
                    "{name} missing at {size:?}"
                );
            }
            if copying {
                assert!(shows(&paint, tr("job.stop")));
            }
        }
    }
}

#[test]
fn confirmation_discards_a_roll_when_the_card_changes() {
    let mut app = routed_app(false);
    app.config = json!({"source":"/Volumes/CARD","root":"/Volumes/PRIMARY","root2":"","date":"2026-06-20","episode_block":"EP101","day":"Day01","unit":"MU","camera":"B_CAM","roll":"auto","media_kind":"camera"});
    app.current_plan = Some(Plan {
        shootday: "20260620_EP101_Day01_MU".into(),
        media_kind: "camera".into(),
        camera: "B_CAM".into(),
        roll: "B_CAM_A002".into(),
        roots: vec![crate::gui_model::PlanRoot {
            root: "/Volumes/PRIMARY".into(),
            ..Default::default()
        }],
        ..Default::default()
    });
    assert_eq!(app.confirmation_roll(), "B_CAM_A002");
    app.config["day"] = json!("Day02");
    assert_eq!(app.confirmation_roll(), tr("guide.auto_roll"));
    app.config["day"] = json!("Day01");
    settle_ingest(&mut app, "finished", "");
    assert_eq!(app.confirmation_roll(), tr("guide.auto_roll"));
    assert!(
        app.current_plan.is_some(),
        "clip review still needs the old plan"
    );
    app.clear_path("source");
    assert!(app.current_plan.is_none());
}

#[test]
fn progress_uses_the_running_route_even_if_the_form_changes() {
    let mut app = copying_app();
    app.config["source"] = json!("/Volumes/NEXT");
    app.config["root"] = json!("/Volumes/NEXT_DESTINATION");
    let paint = painted_window(&mut app, egui::vec2(1024., 700.));
    assert!(shows(
        &paint,
        &trf("hero.copy_title", &[("source", "CARD")])
    ));
    assert!(paint
        .iter()
        .any(|t| t.rect.center().y > 596. && t.text == "PRIMARY"));
    assert!(!paint
        .iter()
        .any(|t| t.rect.center().y > 596. && t.text.contains("NEXT_DESTINATION")));
}

#[test]
fn route_branches_on_desktop_and_stacks_at_high_zoom() {
    for size in [
        egui::vec2(1440., 900.),
        egui::vec2(1024., 700.),
        egui::vec2(682., 467.),
    ] {
        let mut app = routed_app(true);
        let painted = painted_window(&mut app, size);
        let row = |name: &str| {
            painted
                .iter()
                .filter(|t| t.text == name)
                .map(|p| p.rect)
                .find(|r| r.top() < size.y - 92.)
                .unwrap_or_else(|| panic!("missing {name} at {size:?}"))
        };
        let [a, b, c] = ["CARD", "PRIMARY", "BACKUP"].map(row);
        if size.x >= 1024. {
            assert!(
                a.right() < b.left() && (b.left() - c.left()).abs() < 2.,
                "{a:?} {b:?} {c:?}"
            );
            assert!((a.center().y - (b.center().y + c.center().y) / 2.).abs() < 16.);
            assert!((100.0..=136.0).contains(&(c.top() - b.top())));
        } else {
            assert!(
                (a.left() - b.left()).abs() < 2. && (b.left() - c.left()).abs() < 2.,
                "{a:?} {b:?} {c:?}"
            );
            assert!(
                (56.0..=96.0).contains(&(b.top() - a.top())),
                "{size:?} {a:?} {b:?} {c:?}"
            );
            assert!(((c.top() - b.top()) - (b.top() - a.top())).abs() < 2.);
        }
        if size.x >= 1200. {
            assert!(shows(&painted, tr("switch.pdf_report")));
            assert!(painted
                .iter()
                .any(|t| t.text == tr("switch.notify_on") && t.rect.bottom() < size.y - 85.));
        }
    }
}
