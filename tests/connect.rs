//! Exercise the local setup boundary without contacting GitHub or opening a browser.
#![cfg(target_os = "macos")]
use reqwest::{Client, StatusCode};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
};
struct Preview(Child, std::path::PathBuf);
impl Drop for Preview {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.1);
    }
}
#[tokio::test]
async fn private_setup_accepts_only_local_requests() {
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let child = Command::new(env!("CARGO_BIN_EXE_gitterup"))
        .arg("--data")
        .arg(&root)
        .args(["connect", "--org", "example"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut preview = Preview(child, root);
    let url = BufReader::new(preview.0.stdout.take().unwrap())
        .lines()
        .nth(1)
        .unwrap()
        .unwrap();
    let origin = reqwest::Url::parse(&url)
        .unwrap()
        .origin()
        .ascii_serialization();
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client.get(&url).send().await.unwrap();
    assert_eq!(response.headers()["referrer-policy"], "no-referrer");
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body = response.text().await.unwrap();
    assert!(body.contains("https://github.com/organizations/example/settings/apps/new?state="));
    assert!(!body.contains(&url));
    let fake_host = client
        .get(&url)
        .header("host", "example.org")
        .send()
        .await
        .unwrap();
    assert_eq!(fake_host.status(), StatusCode::FORBIDDEN);
    let foreign = client
        .post(format!("{url}/projects"))
        .header("origin", "https://example.org")
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);
    let callback = client
        .get(format!("{origin}/callback?state=wrong&code=test"))
        .send()
        .await
        .unwrap();
    assert_eq!(callback.status(), StatusCode::FORBIDDEN);
    let choice = client
        .post(format!("{url}/choose"))
        .header("origin", &origin)
        .form(&[("project", "example/project")])
        .send()
        .await
        .unwrap();
    assert_eq!(choice.status(), StatusCode::FORBIDDEN);
    assert!(!preview.1.join("project.json").exists());
    assert!(!preview.1.join("app.json").exists());
}
