//! Non-modal release notification. Neither checking nor downloading authorizes a restart.
use crate::theme::S1Colors;
use crate::update::{self, Package, Release, CURRENT};
use egui::{Align2, Context, RichText};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[derive(Default)]
enum State {
    #[default]
    Current,
    Checking,
    Available(Release),
    Downloading,
    Ready(Package),
    Failed(String),
}

#[derive(Default)]
pub struct Updates {
    state: State,
    work: Option<JoinHandle<Result<State, String>>>,
    next_check: Option<Instant>,
    notified: Option<String>,
    open: bool,
}

impl Updates {
    pub fn start(&mut self) {
        self.next_check = Some(Instant::now());
    }

    pub fn check_now(&mut self) {
        self.open = true;
        if self.work.is_none() && !matches!(self.state, State::Ready(_)) {
            self.check();
        }
    }

    fn check(&mut self) {
        if self.next_check.is_some() {
            self.next_check = Some(Instant::now() + Duration::from_secs(3600));
        }
        self.state = State::Checking;
        self.work = Some(thread::spawn(|| {
            Ok(update::check()?.map_or(State::Current, State::Available))
        }));
    }

    fn finish(&mut self, result: Result<State, String>) {
        self.state = result.unwrap_or_else(State::Failed);
        if let State::Available(release) = &self.state {
            if self.notified.as_ref() != Some(&release.tag) {
                self.notified = Some(release.tag.clone());
                self.open = true;
            }
        }
    }

    fn poll(&mut self, busy: bool) {
        if self.work.as_ref().is_some_and(|job| job.is_finished()) {
            let result = self
                .work
                .take()
                .unwrap()
                .join()
                .unwrap_or_else(|_| Err("更新処理に失敗しました".into()));
            self.finish(result);
        }
        if !busy
            && !self.open
            && self.work.is_none()
            && !matches!(self.state, State::Ready(_))
            && self.next_check.is_some_and(|time| Instant::now() >= time)
        {
            self.check();
        }
    }

    /// Called only after the normal save/discard prompt was accepted.
    pub fn stage(&mut self) -> Option<tempfile::NamedTempFile> {
        let State::Ready(package) = &self.state else {
            return None;
        };
        match package.stage() {
            Ok(file) => Some(file),
            Err(e) => {
                self.state = State::Failed(format!("更新ファイルを保存できません: {e}"));
                self.open = true;
                None
            }
        }
    }

    /// True only on a deliberate click on “更新して再起動”.
    pub fn draw(&mut self, ctx: &Context, busy: bool) -> bool {
        self.poll(busy);
        if !self.open || busy {
            return false;
        }
        let mut restart = false;
        let mut open = true;
        egui::Window::new("アップデート")
            .anchor(Align2::RIGHT_TOP, [-16.0, 42.0])
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(204.0);
                ui.add_space(3.0);
                match &self.state {
                    State::Checking | State::Downloading => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(if matches!(self.state, State::Checking) {
                                "更新を確認中…"
                            } else {
                                "ダウンロード中…"
                            });
                        });
                    }
                    State::Current => {
                        ui.label(format!("v{CURRENT} ・ 利用できる更新はありません"));
                    }
                    State::Failed(error) => {
                        ui.label(error);
                        if ui.button("再試行").clicked() {
                            self.check();
                        }
                    }
                    State::Available(release) => {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("v{CURRENT}  →  {}", release.tag))
                                    .strong()
                                    .color(S1Colors::ACCENT()),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.hyperlink_to("更新内容", release.notes());
                                },
                            );
                        });
                        if choices(ui, "ダウンロード", &mut self.open) {
                            let release = release.clone();
                            self.state = State::Downloading;
                            self.work =
                                Some(thread::spawn(move || release.download().map(State::Ready)));
                        }
                    }
                    State::Ready(package) => {
                        ui.label(format!("{} の準備ができました", package.tag));
                        if choices(ui, "更新して再起動", &mut self.open) {
                            restart = true;
                            self.open = false;
                        }
                    }
                }
                ui.add_space(3.0);
            });
        self.open &= open;
        restart
    }
}

fn choices(ui: &mut egui::Ui, primary: &str, open: &mut bool) -> bool {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let fill = crate::theme::mix_color(S1Colors::BG_PANEL(), S1Colors::ACCENT(), 0.32);
        let button = egui::Button::new(RichText::new(primary).strong()).fill(fill);
        let clicked = ui.add_sized([124.0, 26.0], button).clicked();
        if ui
            .add_sized([72.0, 26.0], egui::Button::new("後で"))
            .clicked()
        {
            *open = false;
        }
        clicked
    })
    .inner
}

#[cfg(test)]
impl Updates {
    pub fn example(ready: bool) -> Self {
        let mut updates = Self::default();
        let release = update::tests::sample();
        updates.finish(Ok(State::Available(release.clone())));
        if ready {
            updates.finish(Ok(State::Ready(
                release.package(update::tests::SAMPLE.to_vec()).unwrap(),
            )));
        }
        updates
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{kittest::Queryable, Harness};

    #[test]
    fn later_does_not_download_or_repeat_notifications() {
        let mut h = Harness::builder().build_state(
            |ctx, updates: &mut Updates| {
                assert!(!updates.draw(ctx, false));
            },
            Updates::example(false),
        );
        h.run_steps(5);
        h.get_by_label("後で").click();
        h.run_steps(3);
        let updates = h.state_mut();
        assert!(!updates.open && updates.work.is_none() && updates.stage().is_none());
        updates.finish(Ok(State::Available(update::tests::sample())));
        assert!(!updates.open);
        updates.finish(Err("offline".into()));
        assert!(!updates.open);
        updates.finish(Ok(State::Current));
        assert!(!updates.open);
    }

    #[test]
    fn only_restart_click_requests_install() {
        let mut h = Harness::builder().build_state(
            |ctx, (updates, restart): &mut (Updates, bool)| {
                *restart |= updates.draw(ctx, false);
            },
            (Updates::example(true), false),
        );
        h.run_steps(5);
        assert!(!h.state().1);
        h.get_by_label("更新して再起動").click();
        h.run_steps(3);
        assert!(h.state().1);
    }
}
