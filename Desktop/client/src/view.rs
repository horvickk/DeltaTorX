use eframe::egui;
pub struct App;
impl App {
    pub fn new(_:&eframe::CreationContext<'_>,_:crate::Profile,_:std::path::PathBuf,_:std::sync::mpsc::Sender<crate::Command>,_:std::sync::Arc<std::sync::Mutex<crate::Snapshot>>,_:bool)->Self{Self}
}
impl eframe::App for App {
    fn update(&mut self, _: &egui::Context, _: &mut eframe::Frame){}
}
