fn main() -> eframe::Result {
    eframe::run_native("DeltaTorX", eframe::NativeOptions::default(), Box::new(|_| Ok(Box::new(Desktop))))
}
struct Desktop;
impl eframe::App for Desktop {
    fn update(&mut self, _: &eframe::egui::Context, _: &mut eframe::Frame) {}
}
