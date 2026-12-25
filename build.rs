//! Embed the app icon (assets/icon.ico) as the exe resource so the Windows
//! taskbar button and Explorer show the S icon even without WM_SETICON.
fn main() {
    #[cfg(windows)]
    {
        let mut res = winres::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        if let Err(e) = res.compile() {
            eprintln!("winres: {e}");
        }
    }
}