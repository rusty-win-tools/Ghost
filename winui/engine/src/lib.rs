extern crate self as pulse_ui;
pub mod egui {
    pub use crate::native::SessionSignal as Context;
}

#[path = r"..\..\..\src\desktop.rs"]
mod desktop;
#[path = r"..\..\..\src\guide.rs"]
pub mod guide;
pub mod native;
#[path = r"..\..\..\src\overlay.rs"]
mod overlay;
#[path = r"..\..\..\src\session.rs"]
pub mod session;
#[path = r"..\..\..\src\target.rs"]
pub mod target;
pub mod video;
