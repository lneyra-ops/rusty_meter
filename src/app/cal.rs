//! Temp = calibration mode (full window). Filled in by build 6.
impl super::MyApp {
    pub(super) fn cal_tools_list(&mut self, _ui: &mut egui::Ui, _now: f64) {}
    pub(super) fn cal_panel(&mut self, _ui: &mut egui::Ui, _now: f64) {}
    pub(super) fn cal_target(&self) -> Option<f64> {
        None
    }
    pub(super) fn cal_dialogs(&mut self, _ctx: &egui::Context, _now: f64) {}
}
