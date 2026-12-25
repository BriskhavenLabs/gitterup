//! A small native window for the local manager. Closing it leaves running jobs alone.
use tauri::{WebviewUrl, WebviewWindowBuilder};

fn dashboard() -> Result<tauri::Url, Box<dyn std::error::Error>> {
    let root = dirs::data_local_dir().ok_or("Local application data is unavailable")?;
    let address = std::fs::read_to_string(root.join("gitterup/dashboard.url"))?;
    let url = tauri::Url::parse(address.trim())?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || url.port().is_none()
        || url.path() != "/"
        || !url.username().is_empty()
        || url.password().is_some()
        || !url
            .fragment()
            .is_some_and(|v| v.len() == 32 && v.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err("Invalid dashboard location".into());
    }
    Ok(url)
}
fn main() {
    tauri::Builder::default()
        .setup(|app| {
            let url = dashboard()?;
            let origin = url.origin();
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title("GitterUp")
                .inner_size(1000., 770.)
                .min_inner_size(380., 560.)
                .on_navigation(move |target| target.origin() == origin)
                .build()?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Start the local GitterUp manager before opening the desktop");
}
