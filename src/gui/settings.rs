//! Project identity and configuration surfaces: the Jornada identity
//! form (unidad/camara/roll/media), engine switches, per-card actions
//! grid, and the project profile summary + advanced editor.

use super::*;

impl NativeApp {
    /// Inline name prompt for "Guardar como preset…": text field + Guardar /
    /// Cancelar. Saving persists the preset, refreshes the chips and selects it.
    pub(crate) fn preset_prompt_row(&mut self, ui: &mut egui::Ui) {
        let Some(mut name) = self.preset_prompt.clone() else {
            return;
        };
        ui.add_space(8.0);
        let mut save = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut name)
                    .hint_text(tr("journal.preset_name_hint"))
                    .desired_width((ui.available_width() - 150.0).max(80.0))
                    .background_color(SURFACE_2())
                    .text_color(TEXT())
                    .margin(egui::Margin::symmetric(9, 6)),
            );
            save = ui
                .add_enabled(
                    !name.trim().is_empty(),
                    styled_button(
                        tr("review.save_button"),
                        ButtonTone::Accent,
                        66.0,
                        WEIGHT_SEMIBOLD,
                    ),
                )
                .clicked();
            cancel = ui
                .add(styled_button(
                    tr("dialog.cancel"),
                    ButtonTone::Ghost,
                    70.0,
                    WEIGHT_SEMIBOLD,
                ))
                .clicked();
        });
        if cancel {
            self.preset_prompt = None;
            return;
        }
        if save {
            match crate::server::config::save_user_preset(&name, &self.config) {
                Ok(preset) => {
                    let label = self.preset_label(&preset);
                    self.presets = presets().as_array().cloned().unwrap_or_default();
                    self.config["preset"] = preset["id"].clone();
                    self.save_current_config();
                    self.set_status(
                        StatusTone::Idle,
                        trf("journal.preset_saved", &[("label", &label)]),
                    );
                    self.preset_prompt = None;
                }
                Err(err) => {
                    self.set_status(
                        StatusTone::Fail,
                        trf("journal.preset_save_failed", &[("err", &err.to_string())]),
                    );
                }
            }
        } else {
            self.preset_prompt = Some(name);
        }
    }

    fn identity_field(&mut self, ui: &mut egui::Ui, key: &'static str) {
        let mut value = self.text_value(key);
        ui.add(
            egui::TextEdit::singleline(&mut value)
                .desired_width(ui.available_width())
                .background_color(SURFACE_3())
                .text_color(TEXT())
                .margin(egui::Margin::symmetric(9, 6)),
        );
        self.set_text_field(key, value, true);
    }

    /// Unidad field: MU|DU segmented, plus the current value as a third
    /// segment if it's neither (never silently clobbers a custom unit).
    pub(crate) fn unit_field(&mut self, ui: &mut egui::Ui) {
        let unit = self.text_value("unit");
        let options: Vec<&str> = if unit == "MU" || unit == "DU" || unit.is_empty() {
            vec!["MU", "DU"]
        } else {
            vec!["MU", "DU", unit.as_str()]
        };
        if let Some(picked) = segmented_control(ui, "unit_seg", &options, &unit) {
            self.set_text_field("unit", picked, true);
        }
    }

    pub(crate) fn camera_field(&mut self, ui: &mut egui::Ui) {
        let active_camera = self.text_value("camera");
        let choices = camera_choices(&self.project_form.camera_list(), &active_camera);
        let mut chosen = active_camera.clone();
        // Design v2 §E1: painted double-chevron (11x16, 1.5 stroke) instead
        // of egui's tiny default triangle — `icon_width` widened to 16 so
        // there's room for the whole glyph, not just its silhouette.
        ui.spacing_mut().icon_width = 16.0;
        egui::ComboBox::from_id_salt("camera_picker_combo")
            .width(ui.available_width())
            .truncate()
            .icon(|_ui, rect, _visuals, _open| draw_dual_chevron(_ui.painter(), rect))
            .selected_text(if chosen.is_empty() {
                tr("identity.no_camera").to_string()
            } else {
                chosen.clone()
            })
            .show_ui(ui, |ui| {
                for camera in &choices {
                    ui.selectable_value(&mut chosen, camera.clone(), camera);
                }
            });
        if chosen != active_camera {
            self.set_text_field("camera", chosen.clone(), true);
            // The camera id names its operator (A_CAM → Ana) — same rule the
            // card detection applies, so a manual pick stays coherent.
            if let Some(operator) = crate::server::detect::operator_from_camera(&chosen) {
                self.set_text_field("operator", operator, false);
            }
            self.set_status(
                StatusTone::Idle,
                trf("identity.camera_status", &[("camera", &chosen)]),
            );
        }
    }

    pub(crate) fn media_kind_field(&mut self, ui: &mut egui::Ui) {
        let media_kind = self.text_value("media_kind");
        let camera_label = tr("identity.media_kind_camera");
        let sound_label = tr("identity.media_kind_sound");
        let current_label = if media_kind == "sound" {
            sound_label
        } else {
            camera_label
        };
        if let Some(picked) = segmented_control(
            ui,
            "media_kind_seg",
            &[camera_label, sound_label],
            current_label,
        ) {
            let value = if picked == sound_label {
                "sound"
            } else {
                "camera"
            };
            self.set_text_field("media_kind", value.to_string(), true);
        }
    }

    /// Friendly label for a ladder rung id — the two legacy ids keep their
    /// historical names, any project-defined rung shows id+codec.
    pub(crate) fn proxy_rung_label(rung: &crate::project::ProxyRung) -> String {
        match rung.id.as_str() {
            "editorial" => "Editorial (ProRes)".to_string(),
            "review" => "Review (H.264)".to_string(),
            _ => format!("{} ({})", rung.id, rung.codec),
        }
    }

    pub(crate) fn proxy_field(&mut self, ui: &mut egui::Ui) {
        let profile = self.text_value("proxy_profile");
        let mut chosen = profile.clone();
        // the combo lists the PROJECT's ladder, not a hardcoded pair.
        let ladder = self.project_form.dailies_ladder.clone();
        let selected_label = ladder
            .iter()
            .find(|r| r.id == profile)
            .map(Self::proxy_rung_label)
            .unwrap_or_else(|| profile.clone());
        ui.spacing_mut().icon_width = 16.0; // §E1, see camera_field
        egui::ComboBox::from_id_salt("proxy_profile_combo")
            .width(ui.available_width())
            .truncate()
            .icon(|_ui, rect, _visuals, _open| draw_dual_chevron(_ui.painter(), rect))
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                for rung in &ladder {
                    ui.selectable_value(&mut chosen, rung.id.clone(), Self::proxy_rung_label(rung));
                }
            });
        if chosen != profile {
            self.set_text_field("proxy_profile", chosen, false);
        }
    }

    /// Two-column identity form. Uses `Ui::columns` (not `Grid` + nested
    /// `allocate_ui`, which let content bleed past the panel's real width)
    /// so each cell is genuinely capped to half the panel's inner width.
    pub(crate) fn identity_form(&mut self, ui: &mut egui::Ui) {
        for (key, label) in [
            ("date", tr("identity.date")),
            ("day", tr("identity.day")),
            ("episode_block", tr("identity.episode")),
            ("unit", tr("identity.unit")),
            ("media_kind", tr("route.media")),
            ("camera", tr("identity.camera_eyebrow")),
            ("roll", tr("identity.roll")),
            ("proxy_profile", "Proxy"),
            ("operator", tr("identity.operator")),
        ] {
            ui.push_id(key, |ui| {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_2;
                    ui.allocate_ui_with_layout(
                        egui::vec2(72.0, CONTROL_H),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_width(72.0);
                            ui.add(
                                egui::Label::new(sf_text(
                                    label,
                                    TYPE_SMALL,
                                    WEIGHT_MEDIUM,
                                    MUTED(),
                                ))
                                .truncate(),
                            )
                            .on_hover_text(label);
                        },
                    );
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        match key {
                            "unit" => self.unit_field(ui),
                            "media_kind" => self.media_kind_field(ui),
                            "camera" => self.camera_field(ui),
                            "proxy_profile" => self.proxy_field(ui),
                            "roll" => self.roll_row(ui),
                            _ => self.identity_field(ui, key),
                        }
                    });
                });
            });
        }
    }

    pub(crate) fn roll_row(&mut self, ui: &mut egui::Ui) {
        let roll = self.text_value("roll");
        // An empty manual draft must stay editable across frames.
        let draft_id = ui.make_persistent_id("manual_roll_draft");
        let manual_draft = ui.data(|d| d.get_temp::<bool>(draft_id).unwrap_or(false));
        let auto_on = roll.eq_ignore_ascii_case("auto") || (roll.is_empty() && !manual_draft);
        let auto_label = tr("identity.roll_auto");
        let manual_label = tr("identity.roll_manual");
        let mode = if auto_on { auto_label } else { manual_label };
        ui.vertical(|ui| {
            if let Some(picked) =
                segmented_control(ui, "roll_seg", &[auto_label, manual_label], mode)
            {
                ui.data_mut(|d| d.insert_temp(draft_id, picked != auto_label));
                if picked == auto_label {
                    self.set_text_field("roll", "auto".to_string(), true);
                } else {
                    self.set_text_field("roll", String::new(), true);
                }
            }
            if auto_on && self.current_plan.is_none() {
                return;
            }
            let mut value = if auto_on {
                self.confirmation_roll()
            } else {
                roll.clone()
            };
            ui.add_enabled_ui(!auto_on, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut value)
                        .desired_width(ui.available_width())
                        .background_color(SURFACE_3())
                        .text_color(if auto_on { MUTED() } else { TEXT() })
                        .margin(egui::Margin::symmetric(9, 6)),
                );
            });
            if !auto_on && value != roll {
                self.set_text_field("roll", value, true);
            }
        });
    }

    /// Panel derecho de la Jornada: formulario de identidad, guardado,
    /// interruptores, apariencia, idioma, perfil del proyecto, edición
    /// avanzada y revisión de clips. El mismo contenido abre como
    /// superposición en ventanas estrechas (`panels.rs::jornada_overlay`).
    pub(crate) fn journal_aside(&mut self, ui: &mut egui::Ui) {
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(sf_text(
                tr("panel.journal"),
                TYPE_BODY,
                WEIGHT_SEMIBOLD,
                TEXT(),
            ));
            ui.add_space(SPACE_2);
            self.identity_form(ui);
            ui.add_space(SPACE_3);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let half = ((ui.available_width() - SPACE_2) / 2.0).max(1.0);
                let save = ui.add_sized(
                    egui::vec2(half, BUTTON_H),
                    egui::Button::new(sf_text(
                        tr("journal.save_config_button"),
                        TYPE_SMALL,
                        WEIGHT_SEMIBOLD,
                        TEXT(),
                    ))
                    .fill(SURFACE_3())
                    .stroke(Stroke::NONE)
                    .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL)),
                );
                if save.clicked() && self.save_current_config() {
                    self.set_status(StatusTone::Idle, tr("status.config_saved"));
                }
                ui.add_space(SPACE_2);
                let preset = ui.add_sized(
                    egui::vec2(half, BUTTON_H),
                    egui::Button::new(sf_text(
                        tr("journal.save_as_preset_button"),
                        TYPE_SMALL,
                        WEIGHT_SEMIBOLD,
                        TEXT(),
                    ))
                    .fill(SURFACE_3())
                    .stroke(Stroke::NONE)
                    .corner_radius(egui::CornerRadius::same(RADIUS_CONTROL)),
                );
                if preset.clicked() && self.preset_prompt.is_none() {
                    self.preset_prompt = Some(String::new());
                }
            });
            self.preset_prompt_row(ui);
            ui.add_space(SPACE_3);
            hairline(ui);
            ui.add_space(SPACE_3);
            ui.label(sf_text(
                tr("guide.options"),
                TYPE_BODY,
                WEIGHT_SEMIBOLD,
                TEXT(),
            ));
            ui.add_space(SPACE_2);
            self.switches_panel(ui);
            ui.add_space(SPACE_3);
            egui::CollapsingHeader::new(sf_text(
                tr("guide.preferences"),
                TYPE_BODY,
                WEIGHT_MEDIUM,
                TEXT(),
            ))
            .id_salt("interface_preferences")
            .show_unindented(ui, |ui| {
                self.appearance_row(ui);
                self.lang_row(ui);
            });
            ui.add_space(SPACE_2);
            hairline(ui);
            ui.add_space(SPACE_3);
            self.project_profile_summary(ui);
            ui.add_space(SPACE_3);
            self.project_advanced_editor(ui);
            if self.current_plan.is_some() {
                ui.add_space(SPACE_3);
                self.review_panel(ui);
            }
        });
    }

    /// Design v3 (README §Apariencia, guideline 08): Claro/Oscuro/Automático,
    /// default Automático — the operator prefers light personally but wants
    /// the app to follow each end user's own system setting, not force one.
    /// Persisted like every other Jornada field (`config["appearance"]`);
    /// `sync_appearance` (called every frame from `logic()`) applies it.
    pub(crate) fn appearance_row(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new(tr("appearance.label"))
                .size(TYPE_SMALL)
                .color(MUTED()),
        );
        ui.add_space(SPACE_1);
        let current = self.text_value("appearance");
        let auto_label = tr("appearance.automatic");
        let light_label = tr("appearance.light");
        let dark_label = tr("appearance.dark");
        let active = match current.as_str() {
            "claro" => light_label,
            "oscuro" => dark_label,
            _ => auto_label,
        };
        if let Some(picked) = segmented_control(
            ui,
            "appearance_seg",
            &[auto_label, light_label, dark_label],
            active,
        ) {
            let value = if picked == light_label {
                "claro"
            } else if picked == dark_label {
                "oscuro"
            } else {
                "auto"
            };
            self.set_text_field("appearance", value.to_string(), false);
        }
        ui.add_space(10.0);
    }

    pub(crate) fn switches_panel(&mut self, ui: &mut egui::Ui) {
        let switches: [(&str, &str, &str); 8] = [
            (
                "copy_plan_b",
                tr("switch.copy_plan_b"),
                tr("switch.help.copy_plan_b"),
            ),
            ("asc_mhl", tr("switch.asc_mhl"), tr("switch.help.asc_mhl")),
            // re-read the card after copy to catch a degrading
            // reader; off by default (a full second read costs real time).
            (
                "verify_source",
                tr("switch.verify_source"),
                tr("switch.help.verify_source"),
            ),
            (
                "make_proxies",
                tr("switch.make_proxies"),
                tr("switch.help.make_proxies"),
            ),
            ("pdf", tr("switch.pdf_report"), tr("switch.help.pdf_report")),
            ("force", tr("switch.force"), tr("switch.help.force")),
            // fastest disk becomes primary unless the operator
            // pins the order.
            (
                "keep_root_order",
                tr("switch.keep_root_order"),
                tr("switch.help.keep_root_order"),
            ),
            // notify-on-settle (webhook/notify_cmd), off by default.
            (
                "notify_on",
                tr("switch.notify_on"),
                tr("switch.help.notify_on"),
            ),
        ];
        for (key, label, help) in switches {
            let on = self.bool_value(key);
            let row = ui.horizontal(|ui| {
                ui.set_min_height(26.0);
                ui.spacing_mut().interact_size.y = 26.0;
                let width = (ui.available_width() - 34.0 - ui.spacing().item_spacing.x).max(1.0);
                let caption = ui
                    .allocate_ui_with_layout(
                        egui::vec2(width, 26.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_width(width);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(label).size(TYPE_SMALL).color(TEXT()),
                                )
                                .selectable(false)
                                .truncate(),
                            );
                        },
                    )
                    .response
                    .interact(egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                let toggled = switch_toggle(ui, key, on, label);
                caption.clicked() || toggled
            });
            row.response.on_hover_text(help);
            if row.inner {
                self.set_bool_value(key, !on);
                self.set_status(
                    StatusTone::Idle,
                    trf("status.config_changed", &[("label", label)]),
                );
            }
        }
        if !self.bool_value("notify_on") {
            return;
        }
        ui.add_space(SPACE_3);
        ui.label(
            RichText::new(tr("switch.webhook_label"))
                .size(TYPE_SMALL)
                .color(MUTED()),
        );
        ui.add_space(SPACE_1);
        let mut webhook = self.text_value("notify_webhook");
        ui.add(
            egui::TextEdit::singleline(&mut webhook)
                .hint_text("https://ntfy.sh/mi-canal")
                .desired_width(ui.available_width())
                .background_color(SURFACE_3())
                .text_color(TEXT())
                .margin(egui::Margin::symmetric(9, 6)),
        );
        self.set_text_field("notify_webhook", webhook, false);
    }

    /// Idioma de la interfaz: segmentado Es|En. Escribe `config["lang"]` y
    /// reaplica el idioma al instante (`init_lang`), como hace el arranque.
    pub(crate) fn lang_row(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new(tr("appearance.language"))
                .size(TYPE_SMALL)
                .color(MUTED()),
        );
        ui.add_space(SPACE_1);
        let current = if self.text_value("lang") == "en" {
            "en"
        } else {
            "es"
        };
        let es_label = tr("appearance.lang_es");
        let en_label = tr("appearance.lang_en");
        let active = if current == "en" { en_label } else { es_label };
        if let Some(picked) = segmented_control(ui, "lang_seg", &[es_label, en_label], active) {
            let value = if picked == en_label { "en" } else { "es" };
            self.set_text_field("lang", value.to_string(), false);
            crate::strings::init_lang(&self.config);
        }
        ui.add_space(SPACE_3);
    }

    /// One action-grid cell. Returns true when clicked while enabled.
    pub(crate) fn action_cell(
        &mut self,
        ui: &mut egui::Ui,
        label: &str,
        enabled: bool,
        width: f32,
    ) -> bool {
        // Design v2 §A3: action-grid buttons are 13/500 (was the orphan 12.5).
        let response = ui.add_sized(
            egui::vec2(width, BUTTON_H),
            egui::Button::new(sf_text(
                label,
                13.0,
                WEIGHT_MEDIUM,
                if enabled { TEXT_SOFT() } else { FAINT() },
            ))
            .fill(if enabled { SURFACE_3() } else { SURFACE_2() })
            .stroke(Stroke::NONE)
            .corner_radius(egui::CornerRadius::same(8)),
        );
        enabled && response.clicked()
    }

    pub(crate) fn actions_panel(&mut self, ui: &mut egui::Ui) {
        // Short labels, 2 columns per family, the session reset as a regular cell.
        enum Cell {
            Act(NativeAction, &'static str),
            Reset,
        }
        use Cell::*;
        let families: [(&str, Vec<Cell>); 3] = [
            (
                tr("group.ingesta"),
                vec![
                    Act(NativeAction::MakeProxies, tr("action.make_proxies")),
                    Reset,
                    Act(NativeAction::Plan, tr("action.plan")),
                ],
            ),
            (
                tr("group.verificacion"),
                vec![
                    Act(NativeAction::Doctor, tr("action.doctor")),
                    Act(NativeAction::NextRoll, tr("action.next_roll")),
                ],
            ),
            (
                tr("group.dailies"),
                vec![
                    Act(NativeAction::DaySyncPrep, tr("action.day_sync_prep.grid")),
                    Act(NativeAction::TranscribeSound, tr("action.transcribe_sound")),
                    Act(NativeAction::ReleaseCheck, tr("action.release_check")),
                    Act(NativeAction::ReleaseVerify, tr("action.release_verify")),
                ],
            ),
        ];
        let job_running = self.is_job_running();
        // Sin marco propio: quien llama (el pliegue «Acciones y
        // verificación») lleva el marco de tarjeta.
        for (index, (group, cells)) in families.into_iter().enumerate() {
            if index > 0 {
                ui.add_space(SPACE_3);
            }
            eyebrow(ui, group);
            ui.add_space(SPACE_2);
            // Crash-class fix (2026-07-07): sin guarda, en un frame estrecho
            // o de transición esto se vuelve negativo y `action_cell` entrega
            // a egui un rect degenereado para un botón real de clic.
            let col_width = ((ui.available_width() - SPACE_2) / 2.0).max(1.0);
            let mut pending: Option<NativeAction> = None;
            let mut reset = false;
            for (row_index, pair) in cells.chunks(2).enumerate() {
                if row_index > 0 {
                    ui.add_space(SPACE_2);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = SPACE_2;
                    for cell in pair {
                        match cell {
                            Act(action, label) => {
                                let enabled = !job_running || !action.is_background();
                                if self.action_cell(ui, label, enabled, col_width) {
                                    pending = Some(*action);
                                }
                            }
                            Reset => {
                                if self.action_cell(
                                    ui,
                                    tr("action.reset_session"),
                                    !job_running,
                                    col_width,
                                ) {
                                    reset = true;
                                }
                            }
                        }
                    }
                });
            }
            if let Some(action) = pending {
                self.run_action(action);
            }
            if reset {
                self.reset_session_state();
            }
        }
    }

    /// Compact project identity readout (Proyecto/Rollo/Cámara/DIT),
    /// collapsible. Stays here in the narrow Jornada column because it's the
    /// daily at-a-glance summary, right next to the identity form it
    /// mirrors — deep editing lives in `project_advanced_editor`, in the
    /// wider Operación column, where a 12-field form actually fits.
    pub(crate) fn project_profile_summary(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(SURFACE_1())
            .stroke(hairline_stroke())
            .corner_radius(egui::CornerRadius::same(RADIUS_CARD))
            .inner_margin(egui::Margin::same(0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 16.0).max(1.0));
                        ui.add_space(4.0);
                        if collapsible_header_row(
                            ui,
                            self.project_open,
                            tr("wizard.project_profile"),
                            "folder",
                            None,
                        )
                        .clicked()
                        {
                            self.project_open = !self.project_open;
                        }
                        if !self.project_open {
                            ui.add_space(4.0);
                            return;
                        }
                        ui.add_space(6.0);
                        egui::Grid::new("project_summary_grid")
                            .num_columns(2)
                            .spacing([24.0, 8.0])
                            .show(ui, |ui| {
                                summary_chip(
                                    ui,
                                    tr("wizard.summary_project"),
                                    self.project_form.name.clone(),
                                );
                                summary_chip(
                                    ui,
                                    tr("wizard.summary_roll"),
                                    self.text_value("roll"),
                                );
                                ui.end_row();
                                summary_chip(
                                    ui,
                                    tr("identity.media_kind_camera"),
                                    self.text_value("camera"),
                                );
                                summary_chip(
                                    ui,
                                    tr("wizard.summary_dit"),
                                    self.text_value("operator"),
                                );
                                ui.end_row();
                            });
                        ui.add_space(4.0);
                    });
                });
            });
    }

    /// Deep project profile editor (name/slug/camera roster/layout/roll
    /// grammar/QC/ASC-MHL backend). Lives at the bottom of the wider
    /// Operación column, below Log del motor — a 12-field form that
    /// suffocated in the ~320-372px Jornada column (feedback,
    /// 2026-07-06), and is touched rarely enough that it doesn't compete
    /// with the plan/log for attention there.
    ///
    /// Design v2 (guideline 07 §C) restructure:
    /// - §C1: fields are dimensioned by their own content and labeled
    ///   directly above themselves (`advanced_field`), not laid out in a
    ///   shared `egui::Grid` — the old grid's single label column sized
    ///   itself to the WIDEST label across all 14 rows, so every field
    ///   started ~220px in regardless of its own label's length.
    /// - §C2: 20+ fields grouped by proximity into 4 captioned sections
    ///   (hairline + L1 caption between each), instead of one undivided list.
    /// - §C3: the burn-in options are switches now — one control per
    ///   concept across the whole app, never a checkbox next to a switch.
    /// - §C4 (attempted, reverted): a docked always-visible footer below a
    ///   height-capped internal `ScrollArea` looked right on paper, but
    ///   egui 0.34 sizes a nested `ScrollArea` from the ENCLOSING ui's
    ///   remaining `available_height` (confirmed by instrumenting it live),
    ///   which is already spent by the time content flow reaches this panel
    ///   (plan/hero/job/log above it fill the Operación column's budget) —
    ///   the scroll area collapsed to its ~64px floor, cutting the form to
    ///   2 visible fields. Content flows directly instead; Guardar/Recargar
    ///   sit right after it, reachable via the OUTER column's own scroll
    ///   (which genuinely does extend past its viewport).
    pub(crate) fn project_advanced_editor(&mut self, ui: &mut egui::Ui) {
        let mut save_clicked = false;
        let mut reload_clicked = false;
        let mut pick_lut_clicked = false;
        egui::Frame::new()
            .fill(SURFACE_1())
            .stroke(hairline_stroke())
            .corner_radius(egui::CornerRadius::same(RADIUS_CARD))
            .inner_margin(egui::Margin::same(0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 16.0).max(1.0));
                        ui.add_space(4.0);
                        if collapsible_header_row(
                            ui,
                            self.project_advanced_open,
                            tr("wizard.advanced_edit"),
                            "sliders",
                            None,
                        )
                        .clicked()
                        {
                            self.project_advanced_open = !self.project_advanced_open;
                        }
                        if !self.project_advanced_open {
                            ui.add_space(4.0);
                            return;
                        }
                        ui.add_space(6.0);
                        // §C4 (revised): a nested `ScrollArea` here does NOT
                        // get unbounded height — egui sizes it from the
                        // ENCLOSING ui's remaining `available_height`, which
                        // is already 0 by the time content flow reaches this
                        // panel (plan/hero/job/log above it already spent
                        // the outer Operación column's budget). Confirmed by
                        // instrumenting `ui.available_height()` live: the
                        // scroll area collapsed to its 64px floor instead of
                        // the requested 360, cutting the form to ~2 fields.
                        // Content flows directly instead — the outer column's
                        // OWN scroll (which genuinely does extend past its
                        // viewport) is what makes the rest reachable. Trades
                        // away the "docked footer" nicety for correctness:
                        // every field must be visible over a scroll-past-it
                        // footer that silently ate them.
                        {
                            let pf = &mut self.project_form;

                            // §C2 group 1: Identidad.
                            eyebrow(ui, tr("group.identidad"));
                            ui.add_space(8.0);
                            ui.columns(2, |cols| {
                                advanced_field(
                                    &mut cols[0],
                                    tr("wizard.field_name"),
                                    &mut pf.name,
                                    false,
                                );
                                advanced_field(
                                    &mut cols[1],
                                    tr("wizard.field_slug"),
                                    &mut pf.slug,
                                    false,
                                );
                            });
                            ui.add_space(8.0);
                            ui.columns(2, |cols| {
                                advanced_field(
                                    &mut cols[0],
                                    tr("wizard.field_ascmhl_author"),
                                    &mut pf.ascmhl_author,
                                    false,
                                );
                            });

                            ui.add_space(12.0);
                            hairline(ui);
                            ui.add_space(12.0);

                            // §C2 group 2: Estructura de carpetas.
                            eyebrow(ui, tr("group.estructura_carpetas"));
                            ui.add_space(8.0);
                            ui.columns(2, |cols| {
                                advanced_field(
                                    &mut cols[0],
                                    tr("wizard.field_production_dir"),
                                    &mut pf.production_dir,
                                    true,
                                );
                                advanced_field(
                                    &mut cols[1],
                                    tr("wizard.field_dailies_dir"),
                                    &mut pf.dailies_dir,
                                    true,
                                );
                            });
                            ui.add_space(8.0);
                            ui.columns(2, |cols| {
                                advanced_field(
                                    &mut cols[0],
                                    tr("wizard.field_reports_dir"),
                                    &mut pf.reports_dir,
                                    true,
                                );
                                advanced_field(
                                    &mut cols[1],
                                    tr("wizard.field_camera_media_dir"),
                                    &mut pf.camera_media_dir,
                                    true,
                                );
                            });
                            ui.add_space(8.0);
                            ui.columns(2, |cols| {
                                advanced_field(
                                    &mut cols[0],
                                    tr("wizard.field_sound_media_dir"),
                                    &mut pf.sound_media_dir,
                                    true,
                                );
                            });

                            ui.add_space(12.0);
                            hairline(ui);
                            ui.add_space(12.0);

                            // §C2 group 3: Roll y QC — narrow (96px)
                            // fields in a wrapped row, never wider than
                            // their actual data ("Auto", "1080", "24").
                            eyebrow(ui, tr("group.roll_qc"));
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(SPACE_3, SPACE_2);
                                narrow_advanced_field(
                                    ui,
                                    tr("wizard.field_roll_camera_infix"),
                                    &mut pf.roll_camera_infix,
                                );
                                narrow_advanced_field(
                                    ui,
                                    tr("wizard.field_roll_sound_prefix"),
                                    &mut pf.roll_sound_prefix,
                                );
                                narrow_advanced_field(
                                    ui,
                                    tr("wizard.field_roll_digits"),
                                    &mut pf.roll_digits,
                                );
                                narrow_advanced_field(
                                    ui,
                                    tr("wizard.field_qc_min_width"),
                                    &mut pf.expected_width,
                                );
                                narrow_advanced_field(
                                    ui,
                                    tr("wizard.field_qc_min_height"),
                                    &mut pf.expected_height,
                                );
                                narrow_advanced_field(
                                    ui,
                                    tr("wizard.field_qc_fps"),
                                    &mut pf.expected_fps,
                                );
                            });

                            ui.add_space(12.0);
                            hairline(ui);
                            ui.add_space(12.0);

                            // §C2 group 4: Dailies.
                            eyebrow(ui, tr("group.dailies"));
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(tr("wizard.dailies_look_label"))
                                    .size(TYPE_SMALL)
                                    .color(MUTED()),
                            );
                            ui.add_space(SPACE_1);
                            ui.horizontal(|ui| {
                                ui.add(
                                    egui::TextEdit::singleline(&mut pf.dailies_lut)
                                        .hint_text(tr("wizard.lut_hint"))
                                        .desired_width((ui.available_width() - 90.0).max(60.0))
                                        .background_color(SURFACE_3())
                                        .text_color(TEXT())
                                        .margin(egui::Margin::symmetric(9, 6)),
                                );
                                if ui
                                    .add(styled_button(
                                        tr("wizard.pick_button"),
                                        ButtonTone::Ghost,
                                        80.0,
                                        WEIGHT_SEMIBOLD,
                                    ))
                                    .clicked()
                                {
                                    pick_lut_clicked = true;
                                }
                            });
                            ui.add_space(SPACE_2);
                            ui.label(
                                RichText::new(tr("wizard.camera_roster_label"))
                                    .size(TYPE_SMALL)
                                    .color(MUTED()),
                            );
                            ui.add_space(SPACE_1);
                            ui.add(
                                egui::TextEdit::multiline(&mut pf.cameras)
                                    .desired_rows(3)
                                    .desired_width(f32::INFINITY)
                                    .background_color(SURFACE_3())
                                    .text_color(TEXT())
                                    .margin(egui::Margin::symmetric(9, 7)),
                            );
                            ui.add_space(SPACE_2);
                            // §C3: one control per concept — switches,
                            // not checkboxes, matching every other
                            // binary option in the app.
                            for (on, label) in [
                                (
                                    &mut pf.dailies_burn_timecode,
                                    tr("wizard.burn_timecode_checkbox"),
                                ),
                                (
                                    &mut pf.dailies_burn_clipname,
                                    tr("wizard.burn_clipname_checkbox"),
                                ),
                            ] {
                                ui.horizontal(|ui| {
                                    ui.set_min_height(CONTROL_H);
                                    ui.label(RichText::new(label).size(TYPE_SMALL).color(TEXT()));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if switch_toggle(ui, label, *on, label) {
                                                *on = !*on;
                                            }
                                        },
                                    );
                                });
                            }
                        }
                        ui.add_space(SPACE_3);
                        hairline(ui);
                        ui.add_space(SPACE_3);
                        // §C4: footer, always right after the fields.
                        ui.horizontal(|ui| {
                            if ui
                                .add(styled_button(
                                    tr("wizard.save_project_button"),
                                    ButtonTone::Solid,
                                    150.0,
                                    WEIGHT_SEMIBOLD,
                                ))
                                .clicked()
                            {
                                save_clicked = true;
                            }
                            if ui
                                .add(styled_button(
                                    tr("wizard.reload_button"),
                                    ButtonTone::Ghost,
                                    100.0,
                                    WEIGHT_SEMIBOLD,
                                ))
                                .clicked()
                            {
                                reload_clicked = true;
                            }
                        });
                        ui.add_space(4.0);
                    });
                });
            });
        if save_clicked {
            match self.project_form.save() {
                Ok(()) => self.set_status(StatusTone::Idle, tr("status.project_saved")),
                Err(err) => self.set_status(
                    StatusTone::Fail,
                    trf("status.project_save_failed", &[("err", &err.to_string())]),
                ),
            }
        }
        if reload_clicked {
            self.project_form = ProjectForm::load();
            self.set_status(StatusTone::Idle, tr("status.project_reloaded"));
        }
        if pick_lut_clicked {
            self.pick_lut_file();
        }
    }

    /// `.cube` LUT picker for the dailies look. Mirrors
    /// `choose_volume_path`'s dialog-then-commit pattern but for a single
    /// file with an extension filter; writes straight into the (unsaved)
    /// project form.
    pub(crate) fn pick_lut_file(&mut self) {
        let current = self.project_form.dailies_lut.trim();
        let mut dialog = rfd::FileDialog::new()
            .set_title(tr("wizard.pick_lut_title"))
            .add_filter("LUT 3D", &["cube"]);
        if !current.is_empty() {
            if let Some(dir) = std::path::Path::new(current).parent() {
                dialog = dialog.set_directory(dir);
            }
        }
        if let Some(path) = dialog.pick_file() {
            self.project_form.dailies_lut = path.to_string_lossy().to_string();
        }
    }
}
