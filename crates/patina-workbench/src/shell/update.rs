//! The update notice: an opt-in daily check in the background
//! (`patina.update.checkAutomatically`), "Patina: Check for Updates", and
//! a status bar button that opens the newer release's page. The check
//! itself lives in `crate::update`.

use super::{Shell, ShellMsg, terminal};
use crate::update::{self, Release, UpdateState};
use patina_ui::widgets::Button;
use patina_ui::{Ui, WidgetId};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The first automatic check waits this long after startup.
const STARTUP_DELAY: Duration = Duration::from_secs(10);
/// The background thread re-reads the setting at least this often.
const MAX_SLEEP: Duration = Duration::from_secs(60 * 60);

#[derive(Default)]
pub(super) struct UpdateUi {
    /// The release the notice links to (shown while `Some`).
    pub(super) notice: Option<Release>,
    /// The setting, shared with the background thread.
    pub(super) enabled: Arc<AtomicBool>,
    /// The background thread is running.
    pub(super) running: Arc<AtomicBool>,
    /// "Check for Updates" is waiting for an answer.
    pub(super) checking: bool,
}

/// Clears `running` however the thread ends.
struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Fetches and records the result (the attempt counts toward the daily
/// limit whether it succeeds or not).
fn check_and_record(dir: Option<&Path>) -> Result<Release, String> {
    if let Some(d) = dir {
        let mut s = update::load_state(d);
        s.checked_at = update::unix_now();
        save(d, &s);
    }
    let r = update::fetch();
    if let (Some(d), Ok(rel)) = (dir, &r) {
        let mut s = update::load_state(d);
        s.latest = Some(rel.clone());
        save(d, &s);
    }
    r
}

fn save(dir: &Path, s: &UpdateState) {
    if let Err(e) = update::save_state(dir, s) {
        tracing::warn!("cannot save the update state: {e}");
    }
}

/// The automatic check: due once a day (per machine, through the state
/// file, so several windows do not each ask), until the setting is off or
/// the window has closed.
fn background(
    dir: PathBuf,
    enabled: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    send: super::Sender,
) {
    let _running = Running(running);
    std::thread::sleep(STARTUP_DELAY);
    loop {
        if !enabled.load(Ordering::SeqCst) {
            return;
        }
        let now = update::unix_now();
        let wait = update::load_state(&dir).wait(now);
        if wait == 0 {
            let result = check_and_record(Some(&dir));
            if !send(ShellMsg::Update {
                manual: false,
                result,
            }) {
                return;
            }
            continue;
        }
        std::thread::sleep(Duration::from_secs(wait).min(MAX_SLEEP));
    }
}

impl Shell {
    /// The notice button in the status bar (hidden until needed).
    pub(super) fn build_update_notice(&self, ui: &mut Ui, parent: WidgetId) -> WidgetId {
        let b = ui.add_to(parent, Button::new("Update available").compact());
        ui.set_hidden(b, true);
        b
    }

    /// Applies `patina.update.checkAutomatically`: shows what the last
    /// check found and starts the daily check.
    pub(super) fn update_apply_settings(&mut self, ui: &mut Ui) {
        let on = self.settings.bool("patina.update.checkAutomatically");
        self.update.enabled.store(on, Ordering::SeqCst);
        // Benchmarks and windows without a state directory (tests) never
        // check on their own.
        let (Some(dir), Some(send)) = (self.config.state_dir.clone(), self.proxy.clone()) else {
            return;
        };
        if !on || self.config.fresh_layout {
            return;
        }
        if self.update.notice.is_none()
            && let Some(r) = update::load_state(&dir).latest
            && r.is_newer()
        {
            self.show_update_notice(ui, r);
        }
        if self.update.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let enabled = self.update.enabled.clone();
        let running = self.update.running.clone();
        let spawned = std::thread::Builder::new()
            .name("update-check".into())
            .spawn({
                let running = running.clone();
                move || background(dir, enabled, running, send)
            });
        if let Err(e) = spawned {
            running.store(false, Ordering::SeqCst);
            tracing::warn!("cannot start the update check: {e}");
        }
    }

    /// "Patina: Check for Updates": asks now, whatever the setting.
    pub(super) fn update_check_now(&mut self, ui: &mut Ui) {
        if self.update.checking {
            self.set_message(ui, "Already checking for updates…");
            return;
        }
        let Some(send) = self.proxy.clone() else {
            return;
        };
        let dir = self.config.state_dir.clone();
        self.update.checking = true;
        self.set_message(ui, "Checking for updates…");
        let spawned = std::thread::Builder::new()
            .name("update-check-now".into())
            .spawn(move || {
                let result = check_and_record(dir.as_deref());
                send(ShellMsg::Update {
                    manual: true,
                    result,
                });
            });
        if let Err(e) = spawned {
            self.update.checking = false;
            self.set_message(ui, format!("Cannot check for updates: {e}"));
        }
    }

    pub(super) fn update_result(
        &mut self,
        ui: &mut Ui,
        manual: bool,
        result: Result<Release, String>,
    ) {
        if manual {
            self.update.checking = false;
        }
        match result {
            Ok(r) if r.is_newer() => {
                let v = r.display_version().to_owned();
                tracing::info!(version = %v, "a newer release is available");
                self.show_update_notice(ui, r);
                if manual {
                    self.set_message(
                        ui,
                        format!(
                            "Patina {v} is available (you have {}). Click the notice in the status bar for the release page.",
                            update::CURRENT
                        ),
                    );
                }
            }
            Ok(_) => {
                self.hide_update_notice(ui);
                if manual {
                    self.set_message(ui, format!("Patina {} is up to date.", update::CURRENT));
                }
            }
            Err(e) => {
                tracing::warn!("update check: {e}");
                if manual {
                    self.set_message(ui, format!("Update check failed: {e}"));
                }
            }
        }
    }

    /// Opens the newer release's page (or the releases list).
    pub(super) fn update_open_page(&mut self, ui: &mut Ui) {
        let url = match &self.update.notice {
            Some(r) => r.url.clone(),
            None => update::releases_url(),
        };
        if let Err(e) = terminal::open_url(&url) {
            self.set_message(ui, format!("Cannot open {url}: {e}"));
        }
    }

    fn show_update_notice(&mut self, ui: &mut Ui, r: Release) {
        if let Some(b) = self.ids.status_update {
            let label = format!("Update available: {}", r.display_version());
            ui.update::<Button, _>(b, |btn| btn.set_label(label));
            ui.set_hidden(b, false);
        }
        self.update.notice = Some(r);
    }

    fn hide_update_notice(&mut self, ui: &mut Ui) {
        if let Some(b) = self.ids.status_update {
            ui.set_hidden(b, true);
        }
        self.update.notice = None;
    }
}
